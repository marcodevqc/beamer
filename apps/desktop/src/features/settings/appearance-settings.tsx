import { useId, type ReactNode } from "react";
import { ACCENTS, CORNERS, DEFAULT_APPEARANCE, DENSITIES, MOTIONS, TEXT_SIZES, THEMES, type Appearance } from "../../lib/settings";

type Names<K extends keyof Appearance> = Record<Appearance[K], string>;
const THEME: Names<"theme"> = { auto: "Match system", night: "Night", graphite: "Graphite", tide: "Tide", moss: "Moss", paper: "Paper", frost: "Frost", contrast: "High contrast" };
const ACCENT: Names<"accent"> = { ember: "Ember", amber: "Amber", fern: "Fern", sky: "Sky", violet: "Violet", rose: "Rose", mono: "Mono" };
const TEXT_SIZE: Names<"textSize"> = { small: "Small", normal: "Normal", large: "Large", larger: "Larger" };
const DENSITY: Names<"density"> = { roomy: "Roomy", compact: "Compact" };
const CORNER: Names<"corners"> = { square: "Square", round: "Round" };
const MOTION: Names<"motion"> = { system: "Match system", off: "Off" };

type Props = { value: Appearance; onChange: (change: Partial<Appearance>) => void };

/** Every choice shows at once on the whole window, so there is nothing to preview or save. */
export function AppearanceSettings({ value, onChange }: Props) {
  const changed = (Object.keys(DEFAULT_APPEARANCE) as (keyof Appearance)[]).some((k) => value[k] !== DEFAULT_APPEARANCE[k]);
  return (
    <>
      <Choice legend="Theme" className="themes" options={THEMES} names={THEME} value={value.theme} onChange={(theme) => onChange({ theme })}>
        {(t) => (t === "auto" ? (
          <span className="theme-chip theme-chip--auto" aria-hidden="true"><Chip theme="night" /><Chip theme="paper" /></span>
        ) : (
          <span className="theme-chip" aria-hidden="true"><Chip theme={t} /></span>
        ))}
      </Choice>
      <Choice legend="Accent" className="accents" options={ACCENTS} names={ACCENT} value={value.accent} onChange={(accent) => onChange({ accent })}>
        {(a) => <span className="accent-dot" data-accent={a} aria-hidden="true" />}
      </Choice>
      <div className="choice-grid">
        <Choice legend="Text size" options={TEXT_SIZES} names={TEXT_SIZE} value={value.textSize} onChange={(textSize) => onChange({ textSize })} />
        <Choice legend="Spacing" options={DENSITIES} names={DENSITY} value={value.density} onChange={(density) => onChange({ density })} />
        <Choice legend="Corners" options={CORNERS} names={CORNER} value={value.corners} onChange={(corners) => onChange({ corners })} />
        <Choice legend="Motion" options={MOTIONS} names={MOTION} value={value.motion} onChange={(motion) => onChange({ motion })} />
      </div>
      <div>
        <button type="button" className="btn" disabled={!changed} onClick={() => onChange(DEFAULT_APPEARANCE)}>Reset appearance</button>
      </div>
    </>
  );
}

function Chip({ theme }: { theme: string }) {
  return <span className="chip" data-theme={theme}><i /><i /><b /></span>;
}

function Choice<T extends string>({ legend, options, names, value, onChange, className, children }: {
  legend: string; options: readonly T[]; names: Record<T, string>; value: T; onChange: (v: T) => void; className?: string; children?: (v: T) => ReactNode;
}) {
  const id = useId();
  return (
    <fieldset className="modes">
      <legend className="field-label">{legend}</legend>
      <div className={className ?? "modes-row"}>
        {options.map((o) => (
          <label key={o} className={className ? "swatch" : "mode-option"}>
            <input type="radio" name={id} value={o} checked={value === o} onChange={() => onChange(o)} />
            {children?.(o)}
            <span>{names[o]}</span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}
