import React, { useId } from 'react';

interface NexusLogoProps {
  size?: number;
  variant?: 'obsidian' | 'crystal';
  className?: string;
}

/**
 * Official NexusBlob Spatial Glass NB Monogram Logo with glowing icy-blue orb
 * (matching `assets/logo.svg`).
 */
export const NexusLogo: React.FC<NexusLogoProps> = ({
  size = 24,
  className = '',
}) => {
  const uid = useId().replace(/:/g, '');

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 512 512"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={`shrink-0 ${className}`}
      aria-hidden="true"
    >
      <defs>
        <radialGradient id={`nbGlow-${uid}`} cx="50%" cy="50%" r="50%">
          <stop offset="68%" stopColor="#38BDF8" stopOpacity="0.22" />
          <stop offset="100%" stopColor="#38BDF8" stopOpacity="0" />
        </radialGradient>
        <linearGradient id={`nbBg-${uid}`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#272D38" />
          <stop offset="45%" stopColor="#141820" />
          <stop offset="100%" stopColor="#0B0D12" />
        </linearGradient>
        <linearGradient id={`nbRim-${uid}`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#BAE6FD" stopOpacity="0.65" />
          <stop offset="50%" stopColor="#38BDF8" stopOpacity="0.28" />
          <stop offset="100%" stopColor="#7DD3FC" stopOpacity="0.5" />
        </linearGradient>
        <radialGradient id={`nbSheen-${uid}`} cx="35%" cy="18%" r="58%">
          <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.16" />
          <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
        </radialGradient>
        <radialGradient id={`nbOrb-${uid}`} cx="36%" cy="28%" r="72%">
          <stop offset="0%" stopColor="#E0F2FE" />
          <stop offset="35%" stopColor="#7DD3FC" />
          <stop offset="72%" stopColor="#0EA5E9" />
          <stop offset="100%" stopColor="#0369A1" />
        </radialGradient>
      </defs>

      <rect x="28" y="28" width="456" height="456" rx="116" fill={`url(#nbGlow-${uid})`} />
      <rect
        x="52"
        y="52"
        width="408"
        height="408"
        rx="96"
        fill={`url(#nbBg-${uid})`}
        stroke={`url(#nbRim-${uid})`}
        strokeWidth="8"
      />
      <rect x="54" y="54" width="404" height="404" rx="94" fill={`url(#nbSheen-${uid})`} />

      <g fill="none" stroke="#FFFFFF" strokeWidth="36" strokeLinecap="round" strokeLinejoin="round">
        <path d="M138 352 V176 L262 346 V176" />
        <path d="M262 268 H326 A42 42 0 0 1 326 352 H262" />
      </g>

      <circle cx="322" cy="198" r="46" fill="#38BDF8" opacity="0.28" />
      <circle
        cx="322"
        cy="198"
        r="40"
        fill={`url(#nbOrb-${uid})`}
        stroke="#BAE6FD"
        strokeOpacity="0.75"
        strokeWidth="4"
      />
      <ellipse
        cx="309"
        cy="182"
        rx="14"
        ry="8"
        transform="rotate(-28 309 182)"
        fill="#FFFFFF"
        fillOpacity="0.72"
      />
      <circle cx="335" cy="215" r="5" fill="#E0F2FE" fillOpacity="0.45" />
    </svg>
  );
};
