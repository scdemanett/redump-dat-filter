use crate::app_updater::{self, UpdaterState};
use crate::dat_parser::{
  complete_dat, filter_dat_by_regions, parse_dat, FilteredDatResult, ParsedDat,
};
use crate::redump_download;
use crate::settings;
use crate::types::{
  AppSettings, AppUpdateStatus, BatchFailure, CheckUpdatesResponse, CurrentDatResponse,
  DatLoadPhase, DatVariant, DownloadExtraResponse, DownloadSystemResponse, FilterPreviewResponse,
  GetSettingsResponse, ListSystemsResponse, LoadFromPathResponse, LoadedDatPayload,
  OpenDatResponse, RedumpSystem, SaveAllFilteredResponse, SaveFilterResponse, UpdateAllResponse, SystemDat,
};
use std::path::Path;
use std::sync::Mutex;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};

pub struct LoadedDat {
  pub source_path: String,
  pub original_filename: String,
  pub parsed: ParsedDat,
  /// The source text of a DAT that is saved complete, without region filtering (BIOS).
  complete_xml: Option<String>,
}

impl LoadedDat {
  fn new(
    source_path: String,
    original_filename: String,
    xml: String,
    variant: DatVariant,
  ) -> Result<Self, String> {
    let parsed = parse_dat(&xml)?;
    let complete = variant == DatVariant::Bios || parsed.is_bios();
    Ok(Self {
      source_path,
      original_filename,
      parsed,
      complete_xml: complete.then_some(xml),
    })
  }

  fn filter(&self, regions: &[String]) -> Result<FilteredDatResult, String> {
    match &self.complete_xml {
      Some(xml) => complete_dat(&self.parsed, xml, &self.original_filename),
      None => filter_dat_by_regions(&self.parsed, regions, Some(&self.original_filename)),
    }
  }
}

pub struct LoadedDatState(pub Mutex<Option<LoadedDat>>);

fn build_loaded_payload(state: &LoadedDat) -> LoadedDatPayload {
  LoadedDatPayload {
    file_path: state.source_path.clone(),
    original_filename: state.original_filename.clone(),
    header: state.parsed.header.clone(),
    regions: if state.complete_xml.is_some() {
      Vec::new()
    } else {
      state.parsed.available_regions.clone()
    },
    region_filter: state.complete_xml.is_none(),
    total_games: state.parsed.games.len(),
    descriptor: state.parsed.descriptor.clone(),
    normalized_descriptor: state.parsed.normalized_descriptor.clone(),
    version_label: state.parsed.version_label.clone(),
  }
}

async fn load_state_from_file(app: &AppHandle, file_path: &str) -> Result<LoadedDat, String> {
  redump_download::emit_dat_progress(
    app,
    DatLoadPhase::Reading,
    None,
    "Reading DAT file…",
  );
  tokio::task::yield_now().await;
  let xml = std::fs::read_to_string(file_path)
    .map_err(|e| format!("Failed to read DAT file: {e}"))?;
  redump_download::emit_dat_progress(app, DatLoadPhase::Parsing, None, "Parsing DAT…");
  tokio::task::yield_now().await;
  let original_filename = Path::new(file_path)
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("data.dat")
    .to_string();
  LoadedDat::new(file_path.to_string(), original_filename, xml, DatVariant::Standard)
}

#[tauri::command]
pub fn ping() -> String {
  "pong".into()
}

#[tauri::command]
pub async fn open_dat(
  app: AppHandle,
  state: State<'_, LoadedDatState>,
) -> Result<OpenDatResponse, String> {
  let file_path = app
    .dialog()
    .file()
    .set_title("Select Redump DAT file")
    .add_filter("Redump DAT", &["dat", "xml"])
    .blocking_pick_file();

  let Some(FilePath::Path(path)) = file_path else {
    return Ok(OpenDatResponse {
      canceled: true,
      error: None,
      data: None,
    });
  };

  let path_str = path.to_string_lossy().to_string();
  match load_state_from_file(&app, &path_str).await {
    Ok(loaded) => {
      let data = build_loaded_payload(&loaded);
      *state.0.lock().map_err(|e| e.to_string())? = Some(loaded);
      Ok(OpenDatResponse {
        canceled: false,
        error: None,
        data: Some(data),
      })
    }
    Err(error) => Ok(OpenDatResponse {
      canceled: false,
      error: Some(error),
      data: None,
    }),
  }
}

#[tauri::command]
pub async fn load_from_path(
  app: AppHandle,
  state: State<'_, LoadedDatState>,
  file_path: String,
) -> Result<LoadFromPathResponse, String> {
  if file_path.trim().is_empty() {
    return Ok(LoadFromPathResponse {
      success: false,
      error: Some("No file path provided.".into()),
      data: None,
    });
  }

  match load_state_from_file(&app, &file_path).await {
    Ok(loaded) => {
      let data = build_loaded_payload(&loaded);
      match state.0.lock() {
        Ok(mut guard) => {
          *guard = Some(loaded);
          Ok(LoadFromPathResponse {
            success: true,
            error: None,
            data: Some(data),
          })
        }
        Err(e) => Ok(LoadFromPathResponse {
          success: false,
          error: Some(e.to_string()),
          data: None,
        }),
      }
    }
    Err(error) => Ok(LoadFromPathResponse {
      success: false,
      error: Some(error),
      data: None,
    }),
  }
}

#[tauri::command]
pub fn get_current(state: State<'_, LoadedDatState>) -> CurrentDatResponse {
  match state.0.lock() {
    Ok(guard) => match guard.as_ref() {
      Some(loaded) => CurrentDatResponse {
        loaded: true,
        data: Some(build_loaded_payload(loaded)),
      },
      None => CurrentDatResponse {
        loaded: false,
        data: None,
      },
    },
    Err(_) => CurrentDatResponse {
      loaded: false,
      data: None,
    },
  }
}

#[tauri::command]
pub fn preview_filter(
  state: State<'_, LoadedDatState>,
  regions: Vec<String>,
) -> FilterPreviewResponse {
  let guard = match state.0.lock() {
    Ok(g) => g,
    Err(e) => {
      return FilterPreviewResponse {
        success: false,
        error: Some(e.to_string()),
        header: None,
        summary: None,
        filename: None,
      }
    }
  };

  let Some(loaded) = guard.as_ref() else {
    return FilterPreviewResponse {
      success: false,
      error: Some("No DAT file loaded.".into()),
      header: None,
      summary: None,
      filename: None,
    };
  };

  match loaded.filter(&regions) {
    Ok(result) => FilterPreviewResponse {
      success: true,
      error: None,
      header: Some(result.header),
      summary: Some(result.summary),
      filename: Some(result.filename),
    },
    Err(error) => FilterPreviewResponse {
      success: false,
      error: Some(error),
      header: None,
      summary: None,
      filename: None,
    },
  }
}

#[tauri::command]
pub async fn save_filtered(
  app: AppHandle,
  state: State<'_, LoadedDatState>,
  regions: Vec<String>,
  target_path: Option<String>,
) -> Result<SaveFilterResponse, String> {
  let (xml, filename, header, summary, fallback_dir, title) = {
    let guard = state.0.lock().map_err(|e| e.to_string())?;
    let Some(loaded) = guard.as_ref() else {
      return Ok(SaveFilterResponse {
        success: false,
        canceled: None,
        error: Some("No DAT file loaded.".into()),
        saved_path: None,
        header: None,
        summary: None,
        filename: None,
      });
    };

    let result = match loaded.filter(&regions) {
      Ok(r) => r,
      Err(error) => {
        return Ok(SaveFilterResponse {
          success: false,
          canceled: None,
          error: Some(error),
          saved_path: None,
          header: None,
          summary: None,
          filename: None,
        });
      }
    };

    let fallback_dir = Path::new(&loaded.source_path)
      .parent()
      .map(|p| p.to_path_buf());

    (
      result.xml,
      result.filename,
      result.header,
      result.summary,
      fallback_dir,
      if loaded.complete_xml.is_some() {
        "Save complete DAT file"
      } else {
        "Save filtered DAT file"
      },
    )
  };

  let default_dir = settings::resolve_save_directory(&app, fallback_dir);

  let final_path = if let Some(path) = target_path.filter(|p| !p.trim().is_empty()) {
    path
  } else {
    let mut dialog = app
      .dialog()
      .file()
      .set_title(title)
      .add_filter("Redump DAT", &["dat", "xml"])
      .set_file_name(&filename);

    if let Some(dir) = default_dir {
      dialog = dialog.set_directory(dir);
    }

    let Some(FilePath::Path(path)) = dialog.blocking_save_file() else {
      return Ok(SaveFilterResponse {
        success: false,
        canceled: Some(true),
        error: None,
        saved_path: None,
        header: None,
        summary: None,
        filename: None,
      });
    };
    path.to_string_lossy().to_string()
  };

  if let Err(error) = std::fs::write(&final_path, xml.as_bytes()) {
    return Ok(SaveFilterResponse {
      success: false,
      canceled: None,
      error: Some(format!("Failed to save filtered DAT file: {error}")),
      saved_path: None,
      header: None,
      summary: None,
      filename: None,
    });
  }

  let saved_name = Path::new(&final_path)
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or(&filename)
    .to_string();

  settings::remember_save_directory(&app, &final_path);

  Ok(SaveFilterResponse {
    success: true,
    canceled: None,
    error: None,
    saved_path: Some(final_path),
    header: Some(header),
    summary: Some(summary),
    filename: Some(saved_name),
  })
}

#[tauri::command]
pub async fn get_settings(app: AppHandle) -> GetSettingsResponse {
  let (settings, from_file) = settings::load_settings(&app);
  GetSettingsResponse { settings, from_file }
}

#[tauri::command]
pub async fn save_settings(app: AppHandle, settings: AppSettings) -> Result<AppSettings, String> {
  crate::settings::save_settings(&app, &settings)
}

#[tauri::command]
pub async fn list_systems(app: AppHandle) -> ListSystemsResponse {
  match redump_download::get_system_list(&app, false).await {
    Ok(result) => ListSystemsResponse {
      success: true,
      error: None,
      systems: Some(result.systems),
      source: Some(result.source),
      fetched_at: result.fetched_at,
    },
    Err(error) => ListSystemsResponse {
      success: false,
      error: Some(error),
      systems: None,
      source: None,
      fetched_at: None,
    },
  }
}

#[tauri::command]
pub async fn refresh_systems(app: AppHandle) -> ListSystemsResponse {
  match redump_download::refresh_system_list(&app).await {
    Ok(result) => ListSystemsResponse {
      success: true,
      error: None,
      systems: Some(result.systems),
      source: Some(result.source),
      fetched_at: result.fetched_at,
    },
    Err(error) => {
      if let Ok(fallback) = redump_download::get_system_list(&app, false).await {
        ListSystemsResponse {
          success: false,
          error: Some(error),
          systems: Some(fallback.systems),
          source: Some(fallback.source),
          fetched_at: fallback.fetched_at,
        }
      } else {
        ListSystemsResponse {
          success: false,
          error: Some(error),
          systems: None,
          source: None,
          fetched_at: None,
        }
      }
    }
  }
}

#[tauri::command]
pub async fn check_updates(app: AppHandle, force: Option<bool>) -> CheckUpdatesResponse {
  match redump_download::check_downloaded_updates(&app, force.unwrap_or(false)).await {
    Ok(result) => {
      let (settings, _) = settings::load_settings(&app);
      let update_count = result
        .systems
        .iter()
        .filter(|system| settings::allows_system_slug(&settings, &system.slug))
        .flat_map(|system| &system.dats)
        .filter(|dat| dat.update_available)
        .count();
      CheckUpdatesResponse {
        success: true,
        error: None,
        systems: Some(result.systems),
        source: Some(result.source),
        fetched_at: result.fetched_at,
        update_count: Some(update_count),
      }
    }
    Err(error) => CheckUpdatesResponse {
      success: false,
      error: Some(error),
      systems: None,
      source: None,
      fetched_at: None,
      update_count: None,
    },
  }
}

#[tauri::command]
pub async fn download_system(
  app: AppHandle,
  state: State<'_, LoadedDatState>,
  slug: String,
  force: Option<bool>,
  variant: Option<DatVariant>,
) -> Result<DownloadSystemResponse, String> {
  if slug.trim().is_empty() {
    return Ok(DownloadSystemResponse {
      success: false,
      error: Some("No system selected.".into()),
      data: None,
      from_cache: None,
    });
  }

  let variant = variant.unwrap_or(DatVariant::Standard);

  Ok(
    match redump_download::download_or_load_system(&app, &slug, force.unwrap_or(false), variant).await {
      Ok(downloaded) => {
        redump_download::emit_dat_progress(&app, DatLoadPhase::Parsing, None, "Parsing DAT…");
        tokio::task::yield_now().await;
        match LoadedDat::new(
          downloaded.source_path,
          downloaded.original_filename,
          downloaded.xml,
          variant,
        ) {
          Ok(loaded) => {
            let data = build_loaded_payload(&loaded);
            match state.0.lock() {
              Ok(mut guard) => {
                *guard = Some(loaded);
                DownloadSystemResponse {
                  success: true,
                  error: None,
                  data: Some(data),
                  from_cache: Some(downloaded.from_cache),
                }
              }
              Err(e) => DownloadSystemResponse {
                success: false,
                error: Some(e.to_string()),
                data: None,
                from_cache: None,
              },
            }
          }
          Err(error) => DownloadSystemResponse {
            success: false,
            error: Some(error),
            data: None,
            from_cache: None,
          },
        }
      }
      Err(error) => DownloadSystemResponse {
        success: false,
        error: Some(error),
        data: None,
        from_cache: None,
      },
    },
  )
}

/// Visible systems (per settings) matching `predicate`, from the cached system list.
async fn visible_systems_where(
  app: &AppHandle,
  settings: &AppSettings,
  predicate: impl Fn(&RedumpSystem) -> bool,
) -> Result<Vec<RedumpSystem>, String> {
  let list = redump_download::get_system_list(app, false).await?;
  Ok(
    list
      .systems
      .into_iter()
      .filter(|system| settings::allows_system_slug(settings, &system.slug) && predicate(system))
      .collect(),
  )
}

/// Each DAT matching `predicate` of every visible system, paired with its system.
async fn visible_dats_where(
  app: &AppHandle,
  settings: &AppSettings,
  predicate: impl Fn(&SystemDat) -> bool,
) -> Result<Vec<(RedumpSystem, SystemDat)>, String> {
  let systems = visible_systems_where(app, settings, |_| true).await?;
  Ok(
    systems
      .into_iter()
      .flat_map(|system| {
        let dats: Vec<_> = system.dats.iter().filter(|dat| predicate(dat)).cloned().collect();
        dats.into_iter().map(move |dat| (system.clone(), dat))
      })
      .collect(),
  )
}

#[tauri::command]
pub async fn update_all_systems(app: AppHandle) -> UpdateAllResponse {
  let (settings, _) = settings::load_settings(&app);
  let pending = match visible_dats_where(&app, &settings, |dat| dat.update_available).await {
    Ok(pending) => pending,
    Err(error) => {
      return UpdateAllResponse {
        error: Some(error),
        ..Default::default()
      }
    }
  };

  let total = pending.len();
  let mut updated = Vec::new();
  let mut failed = Vec::new();
  for (index, (system, dat)) in pending.into_iter().enumerate() {
    let name = dat.variant.describe(&system.name);
    let label = format!("{name} ({} of {total})", index + 1);
    match redump_download::download_and_cache_dat(&app, &system.slug, dat.variant, &label).await {
      Ok(_) => updated.push(system.slug),
      Err(error) => failed.push(BatchFailure {
        slug: system.slug,
        name,
        error,
      }),
    }
  }

  let refreshed = redump_download::get_system_list(&app, false).await.ok();
  UpdateAllResponse {
    success: true,
    error: None,
    updated,
    failed,
    source: refreshed.as_ref().map(|list| list.source),
    fetched_at: refreshed.as_ref().and_then(|list| list.fetched_at.clone()),
    systems: refreshed.map(|list| list.systems),
  }
}

/// Filter one cached DAT by the default regions and write it into `directory`.
/// BIOS DATs are written complete.
fn save_filtered_from_cache(
  cached_path: &Path,
  variant: DatVariant,
  source_filename: &str,
  default_regions: &[String],
  directory: &Path,
) -> Result<String, String> {
  let xml = std::fs::read_to_string(cached_path)
    .map_err(|e| format!("Failed to read cached DAT: {e}"))?;
  let save = |result: FilteredDatResult| {
    std::fs::write(directory.join(&result.filename), result.xml.as_bytes())
      .map_err(|e| format!("Failed to save {}: {e}", result.filename))?;
    Ok(result.filename)
  };
  let parsed = parse_dat(&xml)?;
  if variant == DatVariant::Bios {
    return save(complete_dat(&parsed, &xml, source_filename)?);
  }

  // Same selection the UI applies on load: default regions this DAT actually has.
  let regions: Vec<String> = default_regions
    .iter()
    .filter(|region| parsed.available_regions.contains(region))
    .cloned()
    .collect();
  if regions.is_empty() && !default_regions.is_empty() {
    return Err("No games in the default regions.".into());
  }

  save(filter_dat_by_regions(&parsed, &regions, Some(source_filename))?)
}

#[tauri::command]
pub async fn save_all_filtered(app: AppHandle) -> SaveAllFilteredResponse {
  let (settings, _) = settings::load_settings(&app);
  let cached = match visible_dats_where(&app, &settings, |dat| dat.downloaded).await {
    Ok(cached) => cached,
    Err(error) => {
      return SaveAllFilteredResponse {
        error: Some(error),
        ..Default::default()
      }
    }
  };

  if cached.is_empty() {
    return SaveAllFilteredResponse {
      error: Some("No visible systems have a downloaded DAT yet.".into()),
      ..Default::default()
    };
  }

  let mut dialog = app
    .dialog()
    .file()
    .set_title("Choose a folder for the filtered DAT files");
  if let Some(dir) = settings::resolve_save_directory(&app, None) {
    dialog = dialog.set_directory(dir);
  }
  let Some(FilePath::Path(directory)) = dialog.blocking_pick_folder() else {
    return SaveAllFilteredResponse {
      canceled: Some(true),
      ..Default::default()
    };
  };

  let total = cached.len();
  let mut saved = Vec::new();
  let mut failed = Vec::new();
  for (index, (system, dat)) in cached.into_iter().enumerate() {
    let name = dat.variant.describe(&system.name);
    redump_download::emit_dat_progress(
      &app,
      DatLoadPhase::Parsing,
      Some((index * 100 / total) as u8),
      format!("Filtering {name} ({} of {total})…", index + 1),
    );
    tokio::task::yield_now().await;

    let source_filename = redump_download::replace_zip_with_dat(
      dat.cached_filename.as_deref().unwrap_or("data.dat"),
    );
    match save_filtered_from_cache(
      &redump_download::dat_file_path(&app, &system.slug, dat.variant),
      dat.variant,
      &source_filename,
      &settings.default_regions,
      &directory,
    ) {
      Ok(filename) => saved.push(filename),
      Err(error) => failed.push(BatchFailure {
        slug: system.slug,
        name,
        error,
      }),
    }
  }

  if let Some(first) = saved.first() {
    settings::remember_save_directory(&app, &directory.join(first).to_string_lossy());
  }

  SaveAllFilteredResponse {
    success: true,
    canceled: None,
    error: None,
    directory: Some(directory.to_string_lossy().to_string()),
    saved,
    failed,
  }
}

#[tauri::command]
pub async fn save_all_extras(app: AppHandle, kind: String) -> SaveAllFilteredResponse {
  let Some(extra_kind) = redump_download::ExtraKind::from_label(&kind) else {
    return SaveAllFilteredResponse {
      error: Some("Unknown extra download type.".into()),
      ..Default::default()
    };
  };

  let (settings, _) = settings::load_settings(&app);
  let supported = match visible_systems_where(&app, &settings, |system| match extra_kind {
    redump_download::ExtraKind::Cues => system.has_cues,
    redump_download::ExtraKind::Sbi => system.has_sbi,
  })
  .await
  {
    Ok(supported) => supported,
    Err(error) => {
      return SaveAllFilteredResponse {
        error: Some(error),
        ..Default::default()
      }
    }
  };

  if supported.is_empty() {
    return SaveAllFilteredResponse {
      error: Some("No visible systems offer this download.".into()),
      ..Default::default()
    };
  }

  let title = match extra_kind {
    redump_download::ExtraKind::Cues => "Choose a folder for the cuesheet archives",
    redump_download::ExtraKind::Sbi => "Choose a folder for the SBI archives",
  };
  let mut dialog = app.dialog().file().set_title(title);
  if let Some(dir) = settings::resolve_save_directory(&app, None) {
    dialog = dialog.set_directory(dir);
  }
  let Some(FilePath::Path(directory)) = dialog.blocking_pick_folder() else {
    return SaveAllFilteredResponse {
      canceled: Some(true),
      ..Default::default()
    };
  };

  let total = supported.len();
  let mut saved = Vec::new();
  let mut failed = Vec::new();
  for (index, system) in supported.into_iter().enumerate() {
    let label = format!("{} ({} of {total})", system.name, index + 1);
    let result = match redump_download::download_extra(&app, &system.slug, extra_kind, &label).await {
      Ok(downloaded) => std::fs::write(directory.join(&downloaded.filename), &downloaded.bytes)
        .map(|_| downloaded.filename.clone())
        .map_err(|e| format!("Failed to save {}: {e}", downloaded.filename)),
      Err(error) => Err(error),
    };
    match result {
      Ok(filename) => saved.push(filename),
      Err(error) => failed.push(BatchFailure {
        slug: system.slug,
        name: system.name,
        error,
      }),
    }
  }

  if let Some(first) = saved.first() {
    settings::remember_save_directory(&app, &directory.join(first).to_string_lossy());
  }

  SaveAllFilteredResponse {
    success: true,
    canceled: None,
    error: None,
    directory: Some(directory.to_string_lossy().to_string()),
    saved,
    failed,
  }
}

#[tauri::command]
pub async fn download_extra(
  app: AppHandle,
  slug: String,
  kind: String,
) -> Result<DownloadExtraResponse, String> {
  let Some(extra_kind) = redump_download::ExtraKind::from_label(&kind) else {
    return Ok(DownloadExtraResponse {
      success: false,
      canceled: None,
      error: Some("Unknown extra download type.".into()),
      saved_path: None,
      filename: None,
    });
  };

  if slug.trim().is_empty() {
    return Ok(DownloadExtraResponse {
      success: false,
      canceled: None,
      error: Some("No system selected.".into()),
      saved_path: None,
      filename: None,
    });
  }

  let downloaded = match redump_download::download_extra(&app, &slug, extra_kind, extra_kind.label()).await {
    Ok(result) => result,
    Err(error) => {
      return Ok(DownloadExtraResponse {
        success: false,
        canceled: None,
        error: Some(error),
        saved_path: None,
        filename: None,
      });
    }
  };

  redump_download::emit_dat_progress(
    &app,
    DatLoadPhase::Downloading,
    Some(100),
    "Choose where to save…",
  );

  let default_dir = settings::resolve_save_directory(&app, None);
  let title = match extra_kind {
    redump_download::ExtraKind::Cues => "Save cuesheets",
    redump_download::ExtraKind::Sbi => "Save SBI archive",
  };
  let mut dialog = app
    .dialog()
    .file()
    .set_title(title)
    .add_filter("ZIP archive", &["zip"])
    .set_file_name(&downloaded.filename);

  if let Some(dir) = default_dir {
    dialog = dialog.set_directory(dir);
  }

  let Some(FilePath::Path(path)) = dialog.blocking_save_file() else {
    return Ok(DownloadExtraResponse {
      success: false,
      canceled: Some(true),
      error: None,
      saved_path: None,
      filename: None,
    });
  };

  let final_path = path.to_string_lossy().to_string();
  if let Err(error) = std::fs::write(&final_path, &downloaded.bytes) {
    return Ok(DownloadExtraResponse {
      success: false,
      canceled: None,
      error: Some(format!("Failed to save {}: {error}", downloaded.filename)),
      saved_path: None,
      filename: None,
    });
  }

  settings::remember_save_directory(&app, &final_path);
  let saved_name = Path::new(&final_path)
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or(&downloaded.filename)
    .to_string();

  Ok(DownloadExtraResponse {
    success: true,
    canceled: None,
    error: None,
    saved_path: Some(final_path),
    filename: Some(saved_name),
  })
}

#[tauri::command]
pub fn get_app_version(app: AppHandle) -> String {
  app.package_info().version.to_string()
}

#[tauri::command]
pub fn get_app_update_status(updater: State<'_, UpdaterState>) -> AppUpdateStatus {
  app_updater::get_last_status(&updater)
}

#[tauri::command]
pub async fn check_for_updates(
  app: AppHandle,
  updater: State<'_, UpdaterState>,
  manual: Option<bool>,
) -> Result<AppUpdateStatus, String> {
  Ok(app_updater::check_for_app_updates(&app, &updater, manual.unwrap_or(true)).await)
}

#[tauri::command]
pub async fn download_update(
  app: AppHandle,
  updater: State<'_, UpdaterState>,
) -> Result<AppUpdateStatus, String> {
  Ok(app_updater::download_app_update(&app, &updater).await)
}

#[tauri::command]
pub async fn install_update(
  app: AppHandle,
  updater: State<'_, UpdaterState>,
) -> Result<AppUpdateStatus, String> {
  Ok(app_updater::install_app_update(&app, &updater).await)
}

#[cfg(test)]
mod tests {
  use super::save_filtered_from_cache;
  use crate::types::DatVariant;

  #[test]
  fn save_all_writes_bios_dats_complete() {
    let dir = std::env::temp_dir().join(format!("redump-bios-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = "<datafile>\n\t<header><name>Sony - PlayStation - BIOS Images</name></header>\n\t<machine name=\"ps-10j\"/>\n</datafile>\n";
    let cached = dir.join("data.dat");
    std::fs::write(&cached, xml).unwrap();

    let save = |variant| {
      let regions = ["USA".to_string()];
      save_filtered_from_cache(&cached, variant, "PS1 BIOS (1).dat", &regions, &dir)
    };
    assert_eq!(save(DatVariant::Bios).unwrap(), "PS1 BIOS (1).dat");
    assert_eq!(std::fs::read_to_string(dir.join("PS1 BIOS (1).dat")).unwrap(), xml);
    // Any other DAT with nothing in the default regions is still skipped.
    assert!(save(DatVariant::Standard).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
  }
}
