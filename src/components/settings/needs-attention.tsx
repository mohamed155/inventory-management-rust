import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button.tsx';
import { formatDate } from '@/lib/format-date.ts';
import { isAcknowledgeable, issueDetailText, issueKindLabel } from '@/lib/ledger-labels.ts';
import type { DataIssueRow, RecordLink } from '@/models/ledger.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

type NeedsAttentionProps = {
  issues: DataIssueRow[];
  /** Workers never see the list (FR-044); the section renders nothing for them. */
  isAdmin: boolean;
  onAcknowledge: (id: string) => void;
  onOpenRecord?: (link: RecordLink) => void;
};

function recordLink(issue: DataIssueRow): RecordLink | null {
  if (issue.batchId) return { kind: 'batch', id: issue.batchId };
  if (issue.saleId) return { kind: 'sale', id: issue.saleId };
  if (issue.purchaseId) return { kind: 'purchase', id: issue.purchaseId };
  return null;
}

/** Open items only: an item leaves the list once a correction or an acknowledgement closes it. */
function NeedsAttention({ issues, isAdmin, onAcknowledge, onOpenRecord }: NeedsAttentionProps) {
  const { t } = useTranslation();
  const dateFormat = useCurrentSettings((s) => s.dateFormat);

  if (!isAdmin) return null;
  const open = issues.filter((issue) => issue.resolvedAt === null);

  return (
    <section aria-labelledby="needs-attention-title" className="space-y-3">
      <h2 id="needs-attention-title" className="text-lg font-semibold">
        {t('Needs attention')}
      </h2>
      {open.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t('Nothing needs attention')}</p>
      ) : (
        <ul className="divide-y rounded-md border">
          {open.map((issue) => {
            const link = recordLink(issue);
            const detail = issueDetailText(t, issue.kind, issue.detail);
            return (
              <li key={issue.id} className="flex flex-wrap items-start gap-x-4 gap-y-2 p-3 text-sm">
                <div className="min-w-0 flex-1 space-y-1">
                  <p className="font-medium">{issueKindLabel(t, issue.kind)}</p>
                  <p className="break-words">{issue.label}</p>
                  {detail && <p className="break-words text-muted-foreground">{detail}</p>}
                  <p className="text-muted-foreground">{`${t('Detected')}: ${formatDate(issue.detectedAt, dateFormat)}`}</p>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  {isAcknowledgeable(issue.kind) ? (
                    <Button variant="outline" onClick={() => onAcknowledge(issue.id)}>
                      {t('Acknowledge')}
                    </Button>
                  ) : (
                    <span className="text-muted-foreground">{t('Fix with a correction')}</span>
                  )}
                  {link && onOpenRecord && (
                    <Button variant="link" className="h-auto p-0" onClick={() => onOpenRecord(link)}>
                      {t('Open record')}
                    </Button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

export default NeedsAttention;
