import React from 'react';

interface OdometerNumberProps {
  value: number | string;
  suffix?: string;
  className?: string;
}

const DIGITS = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];

/**
 * Video-2 Mechanical Odometer Digit Roll (Pure CSS GPU translate3d)
 * Smoothly rolls each numeric digit column while keeping punctuation static.
 */
export const OdometerNumber: React.FC<OdometerNumberProps> = ({
  value,
  suffix = '',
  className = '',
}) => {
  const chars = String(value).split('');

  return (
    <span className={`inline-flex items-baseline font-mono tabular-nums ${className}`}>
      {chars.map((ch, idx) => {
        const digitIdx = DIGITS.indexOf(ch);
        if (digitIdx === -1) {
          return (
            <span key={`sep-${idx}`} className="inline-block">
              {ch}
            </span>
          );
        }

        return (
          <span
            key={`col-${idx}`}
            className="relative inline-block h-[1.15em] overflow-hidden leading-[1.15em] align-baseline"
            aria-hidden="true"
          >
            <span
              className="flex flex-col transition-transform duration-500 ease-[cubic-bezier(0.22,1,0.36,1)] will-change-transform"
              style={{ transform: `translate3d(0, -${digitIdx * 10}%, 0)` }}
            >
              {DIGITS.map((d) => (
                <span key={d} className="h-[1.15em] leading-[1.15em] block text-center">
                  {d}
                </span>
              ))}
            </span>
          </span>
        );
      })}
      {suffix && <span className="ml-0.5">{suffix}</span>}
    </span>
  );
};

interface SegmentedMeterProps {
  percent: number;
  segments?: number;
  tone?: 'cyan' | 'emerald' | 'amber' | 'red';
  className?: string;
}

/**
 * Video-2 Segmented LED Matrix Meter (Pure CSS, Zero Bloat)
 */
export const SegmentedMeter: React.FC<SegmentedMeterProps> = ({
  percent,
  segments = 16,
  tone = 'cyan',
  className = '',
}) => {
  const clamped = Math.max(0, Math.min(100, percent));
  const litCount = Math.round((clamped / 100) * segments);

  const activeColor =
    tone === 'red'
      ? 'bg-red-500 dark:bg-red-400/80 shadow-[0_0_8px_rgba(239,68,68,0.40)]'
      : tone === 'amber'
      ? 'bg-amber-500 dark:bg-[#e2b76b] shadow-[0_0_8px_rgba(245,158,11,0.35)]'
      : tone === 'emerald'
      ? 'bg-emerald-500 dark:bg-emerald-400/75 shadow-[0_0_8px_rgba(16,185,129,0.35)]'
      : 'bg-sky-500 dark:bg-[#e2b76b] shadow-[0_0_8px_rgba(56,189,248,0.35)] dark:shadow-[0_0_8px_rgba(226,183,107,0.3)]';

  return (
    <div className={`flex items-center gap-[3px] ${className}`} aria-label={`${Math.round(clamped)}%`}>
      {Array.from({ length: segments }).map((_, i) => {
        const isLit = i < litCount;
        return (
          <span
            key={i}
            style={{ animationDelay: `${i * 18}ms` }}
            className={`flex-1 h-2.5 rounded-[3px] transition-colors duration-300 ${
              isLit
                ? `${activeColor} led-segment-on`
                : 'bg-black/10 dark:bg-white/10'
            }`}
          />
        );
      })}
    </div>
  );
};
