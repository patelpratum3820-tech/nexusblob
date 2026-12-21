import React, { useId } from 'react';

interface NexusLogoProps {
  size?: number;
  variant?: 'obsidian' | 'crystal';
  className?: string;
}

/**
 * NexusBlob Spatial Glass Logo: supports frosted crystal sphere ('crystal', default)
 * and dark obsidian hex prism ('obsidian').
 */
export const NexusLogo: React.FC<NexusLogoProps> = ({
  size = 24,
  variant = 'crystal',
  className = '',
}) => {
  const uid = useId().replace(/:/g, '');

  if (variant === 'obsidian') {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 36 36"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        className={`shrink-0 ${className}`}
        aria-hidden="true"
      >
        <path
          d="M18 3L30.99 10.5V25.5L18 33L5.01 25.5V10.5L18 3Z"
          fill="#141518"
          stroke="rgba(255,255,255,0.2)"
          strokeWidth="1"
        />
        <path
          d="M12.5 23.2V12.8L23.5 23.2V12.8"
          stroke="#FFFFFF"
          strokeWidth="2.8"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    );
  }

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 64 64"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={`shrink-0 ${className}`}
      aria-hidden="true"
    >
      <defs>
        <radialGradient id={`nbOrb-${uid}`} cx="35%" cy="28%" r="72%">
          <stop offset="0%" stopColor="#E0F2FE" />
          <stop offset="48%" stopColor="#38BDF8" />
          <stop offset="85%" stopColor="#0071A4" />
          <stop offset="100%" stopColor="#0F172A" />
        </radialGradient>
        <linearGradient id={`nbRim-${uid}`} x1="8" y1="8" x2="56" y2="56" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.95" />
          <stop offset="55%" stopColor="#67E8F9" />
          <stop offset="100%" stopColor="#0066CC" />
        </linearGradient>
      </defs>

      <circle
        cx="32"
        cy="32"
        r="27"
        fill={`url(#nbOrb-${uid})`}
        stroke={`url(#nbRim-${uid})`}
        strokeWidth="2.5"
      />
      <path
        d="M17 20C21.5 13 30 10.5 39 12.2C32 13.8 25 17 20 23C18.2 25 15.8 22 17 20Z"
        fill="#FFFFFF"
        fillOpacity="0.52"
      />
      <path
        d="M22.5 42V22L41.5 42V22"
        stroke="#FFFFFF"
        strokeWidth="4.2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
};
