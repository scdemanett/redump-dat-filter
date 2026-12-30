import type { DatVariant } from '../shared';

interface DatVariantToggleProps {
  /** The DATs the selected system offers, in display order. */
  options: DatVariant[];
  value: DatVariant;
  onChange: (value: DatVariant) => void;
  disabled?: boolean;
}

const LABELS: Record<DatVariant, { label: string; title: string }> = {
  standard: { label: 'DAT', title: 'Main DAT' },
  extras: { label: 'Extras', title: 'Extras DAT: additional files for this system’s discs' },
  decrypted: { label: 'Decrypted', title: 'Decrypted DAT: hashes of the decrypted disc images' },
  bios: { label: 'BIOS', title: 'BIOS DAT: always saved complete, without region filtering' }
};

export function DatVariantToggle({ options, value, onChange, disabled = false }: DatVariantToggleProps) {
  return (
    <div
      className={`theme-toggle theme-toggle--compact${disabled ? ' is-disabled' : ''}`}
      role="group"
      aria-label="DAT type"
      aria-disabled={disabled}
    >
      {options.map((option) => (
        <button
          key={option}
          type="button"
          className={`theme-toggle__option ${value === option ? 'is-active' : ''}`}
          onClick={() => onChange(option)}
          aria-pressed={value === option}
          disabled={disabled}
          title={LABELS[option].title}
        >
          <span>{LABELS[option].label}</span>
        </button>
      ))}
    </div>
  );
}
