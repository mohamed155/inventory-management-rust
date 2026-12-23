import { useTranslation } from 'react-i18next';
import type { RecordNotice } from '@/hooks/use-record-changed.ts';

export function RecordChangedNotice({ notice }: { notice: RecordNotice | null }) {
  const { t } = useTranslation();
  if (!notice) return null;
  return (
    <p role="alert" className="text-sm text-amber-600">
      {notice === 'deleted'
        ? t('This record was deleted and cannot be saved.')
        : t('This record changed while you were editing it. Check the values before saving.')}
    </p>
  );
}
