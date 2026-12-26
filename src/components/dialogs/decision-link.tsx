import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router';
import { Button } from '@/components/ui/button.tsx';

/** To the history entry of the conflict whose resolution made an entry (spec 012, FR-052). */
function DecisionLink({ entryId }: { entryId: string }) {
  const { t } = useTranslation();
  const navigate = useNavigate();

  return (
    <Button
      type="button"
      variant="link"
      className="h-auto p-0 pointer-coarse:min-h-11 print:hidden"
      onClick={() => navigate(`/conflicts?${new URLSearchParams({ tab: 'history', entry: entryId })}`)}
    >
      {t('View decision')}
    </Button>
  );
}

export default DecisionLink;
