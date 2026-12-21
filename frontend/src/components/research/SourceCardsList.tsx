import React from 'react';
import { BookOpenCheck, Check, Copy, ExternalLink } from 'lucide-react';
import { ResearchSource } from '../../types';

interface SourceCardsListProps {
  sources: ResearchSource[];
  copiedUrl?: string | null;
  onCopyUrl?: (url: string) => void;
}

export const SourceCardsList: React.FC<SourceCardsListProps> = ({
  sources,
  copiedUrl,
  onCopyUrl,
}) => {
  if (!sources || sources.length === 0) return null;

  return (
    <div className="space-y-2 pt-1">
      <div className="flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider text-spatial-muted">
        <BookOpenCheck className="w-3.5 h-3.5 text-spatial-teal" />
        <span>Cited Sources ({sources.length})</span>
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
        {sources.map((src, idx) => (
          <div
            key={`${src.url}-${idx}`}
            className="rounded-2xl vision-field p-3 space-y-1.5 border border-black/[0.06] dark:border-white/[0.08]"
          >
            <div className="flex items-start justify-between gap-2">
              <div className="min-w-0">
                <div className="text-[11.5px] font-semibold text-spatial-ink truncate" title={src.title}>
                  {src.title || src.domain}
                </div>
                <span className="inline-block text-[10px] font-mono px-2 py-0.5 rounded-full bg-black/[0.05] dark:bg-white/[0.07] text-spatial-teal mt-0.5">
                  {src.domain}
                </span>
              </div>

              <div className="flex items-center gap-1 shrink-0">
                {onCopyUrl && (
                  <button
                    type="button"
                    onClick={() => onCopyUrl(src.url)}
                    className="p-1 rounded-full hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-spatial-muted hover:text-spatial-ink"
                    title="Copy source URL"
                  >
                    {copiedUrl === src.url ? (
                      <Check className="w-3 h-3 text-spatial-green" />
                    ) : (
                      <Copy className="w-3 h-3" />
                    )}
                  </button>
                )}
                {src.url.startsWith('https://') && (
                  <a
                    href={src.url}
                    target="_blank"
                    rel="noreferrer"
                    className="p-1 rounded-full hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-spatial-muted hover:text-spatial-ink"
                    title="Open source URL"
                  >
                    <ExternalLink className="w-3 h-3" />
                  </a>
                )}
              </div>
            </div>

            {src.excerpt && (
              <p className="text-[11px] text-spatial-muted leading-snug line-clamp-3 border-l-2 border-spatial-teal/50 pl-2">
                {src.excerpt}
              </p>
            )}

            <div className="text-[10px] font-mono text-spatial-muted truncate">{src.url}</div>
          </div>
        ))}
      </div>
    </div>
  );
};
