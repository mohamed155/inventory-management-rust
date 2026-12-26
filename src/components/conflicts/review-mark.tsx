import { MessageCircleQuestion } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router';
import { useConflictMarks } from '@/components/conflicts/use-conflicts.ts';
import { Button } from '@/components/ui/button.tsx';
import { cn } from '@/lib/utils.ts';

export type MarkedRecord = { type: string; id: string | null | undefined };

type ReviewMarkProps = {
  records: MarkedRecord[];
  /** Decides whether to leave: it calls `go` when it may. Without it the mark leaves at once. */
  onOpen?: (go: () => void) => void;
  className?: string;
};

/**
 * "Needs review" on a record in an unresolved conflict (spec 012, FR-013). `records` are what one row
 * stands for: a batch row is both its batch and its product. It never goes on paper.
 */
export function ReviewMark({ records, ...props }: ReviewMarkProps) {
  const marks = useConflictMarks();
  const marked = records.filter((record) =>
    marks?.some((mark) => mark.recordType === record.type && mark.recordId === record.id),
  );
  if (marked.length === 0) return null;
  const ids = marked.map((record) => record.id as string);
  const conflicts = new Set(
    marks
      ?.filter((mark) =>
        marked.some((record) => mark.recordType === record.type && mark.recordId === record.id),
      )
      .flatMap((mark) => mark.conflictIds),
  );
  // With one conflict the mark opens it; with several, their list.
  const [only] = conflicts.size === 1 ? conflicts : [];
  return <MarkButton ids={ids} conflictId={only} {...props} />;
}

/** Apart from the mark, so that only a shown mark needs a router. */
function MarkButton({
  ids,
  conflictId,
  onOpen,
  className,
}: Omit<ReviewMarkProps, 'records'> & { ids: string[]; conflictId?: string }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const go = () =>
    navigate(`/conflicts?${new URLSearchParams(ids.map((id) => ['record', id]))}`, {
      state: conflictId ? { conflict: conflictId } : null,
    });

  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className={cn(
        'h-7 gap-1 border-amber-600 bg-amber-50 px-2 text-xs text-amber-900 pointer-coarse:min-h-11 print:hidden',
        className,
      )}
      onClick={() => (onOpen ? onOpen(go) : go())}
    >
      <MessageCircleQuestion aria-hidden="true" />
      {t('conflicts.mark.label')}
    </Button>
  );
}
