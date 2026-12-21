import React, { useId } from 'react';

interface NexusLogoProps {
  size?: number;
  variant?: 'obsidian' | 'crystal';
  className?: string;
}

/**
 * Finalized NexusBlob Brand Icon:
 * Obsidian Apple-Squircle + Shared-Spine Liquid White "Nb" + Glowing Icy-Cyan Orb
 */
export const NexusLogo: React.FC<NexusLogoProps> = ({
  size = 24,
  variant = 'obsidian',
  className = '',
}) => {
  const uid = useId().replace(/:/g, '');
  const bgId = `nb-bg-${uid}`;
  const rimId = `nb-rim-${uid}`;
  const orbId = `nb-orb-${uid}`;

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 40 40"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={className}
      aria-label="NexusBlob logo"
    >
      <defs>
        <linearGradient id={bgId} x1="4" y1="2" x2="36" y2="38" gradientUnits="userSpaceOnUse">
          {variant === 'crystal' ? (
            <>
              <stop offset="0%" stopColor="#1E2534" />
              <stop offset="55%" stopColor="#121620" />
              <stop offset="100%" stopColor="#0B0D12" />
            </>
          ) : (
            <>
              <stop offset="0%" stopColor="#1C1F27" />
              <stop offset="100%" stopColor="#0E1015" />
            </>
          )}
        </linearGradient>

        <linearGradient id={rimId} x1="4" y1="2" x2="36" y2="38" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="rgba(255,255,255,0.42)" />
          <stop offset="50%" stopColor="rgba(56,189,248,0.28)" />
          <stop offset="100%" stopColor="rgba(255,255,255,0.12)" />
        </linearGradient>

        <radialGradient id={orbId} cx="36%" cy="30%" r="68%">
          <stop offset="0%" stopColor="#E0F2FE" />
          <stop offset="48%" stopColor="#38BDF8" />
          <stop offset="100%" stopColor="#0071A4" />
        </radialGradient>
      </defs>

      {/* Apple-style Obsidian Glass Squircle */}
      <rect
        x="2"
        y="2"
        width="36"
        height="36"
        rx="10"
        fill={`url(#${bgId})`}
        stroke={`url(#${rimId})`}
        strokeWidth="1.25"
      />

      {/* Shared-spine white "N" + lower "b" loop */}
      <path
        d="M9.5 27.5V13.2L19.2 27.2V13.2"
        stroke="#FFFFFF"
        strokeWidth="3.1"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M19.2 21.4H25.2C28.4 21.4 28.4 27.5 25.2 27.5H19.2"
        stroke="#FFFFFF"
        strokeWidth="3.1"
        strokeLinecap="round"
        strokeLinejoin="round"
      />

      {/* Living Icy-Cyan Liquid Blob Orb forming upper "B" counter */}
      <circle cx="25.3" cy="14.3" r="4.1" fill={`url(#${orbId})`} />
      <circle cx="23.9" cy="12.9" r="1.25" fill="rgba(255,255,255,0.82)" />
    </svg>
  );
};
