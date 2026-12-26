import { useEffect } from 'react';
import { useLocation, useNavigate } from 'react-router';
import { toast } from 'sonner';

/** A record to open, sent in the navigation state as `open`. */
export type LinkedRecord = { type: string; id: string };

/**
 * Opens a record that a link asked this page for (spec 012, FR-047a). Asked once: the request leaves
 * the history, so that coming back does not open it again. `open` does nothing for a record that is gone.
 */
export function useLinkedRecord(
  types: readonly string[],
  open: (record: LinkedRecord) => void | Promise<void>,
) {
  const location = useLocation();
  const navigate = useNavigate();

  useEffect(() => {
    const record = (location.state as { open?: LinkedRecord } | null)?.open;
    if (!record || !types.includes(record.type)) return;
    void navigate(
      { pathname: location.pathname, search: location.search },
      { replace: true, state: null },
    );
    void (async () => {
      try {
        await open(record);
      } catch (error) {
        toast.error(error instanceof Error ? error.message : String(error));
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once for each arrival.
  }, [location.key]);
}
