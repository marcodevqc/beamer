/** A file name cut in the middle when it doesn't fit, so "…FINAL-v3.mkv" and "…FINAL-v4.mkv" stay apart. */
export function MidName({ name, className = "" }: { name: string; className?: string }) {
  const chars = Array.from(name);
  const cut = chars.length > 24 ? chars.length - 12 : chars.length;
  return (
    <span className={`mid-name ${className}`} title={name}>
      <span>{chars.slice(0, cut).join("")}</span>
      {cut < chars.length && <span>{chars.slice(cut).join("")}</span>}
    </span>
  );
}
