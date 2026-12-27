export function BrandMark({ size = 40, className = "" }: { size?: number; className?: string }) {
  return (
    <img
      src="/app-icon.png"
      width={size}
      height={size}
      className={`brand-mark ${className}`}
      alt=""
      draggable={false}
    />
  );
}
