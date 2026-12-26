import { MutationCache, QueryCache, QueryClient } from '@tanstack/react-query';
import i18n from 'i18next';
import { toast } from 'sonner';
import { BackendError } from '@/lib/backend-errors.ts';
import { onLocalWrite } from '@/lib/local-writes.ts';
import '@/i18n/i18n.ts';

const isNotImplemented = (error: unknown) =>
  error instanceof BackendError && error.code === 'NOT_IMPLEMENTED';

const isInvalidDashboardSetting = (error: unknown) =>
  error instanceof BackendError && error.code === 'INVALID_DASHBOARD_SETTING';

const showDatabaseError = (error: Error) => {
  toast.error(i18n.t('Database error'), { description: error.message });
};

/** A page that is not ported yet opens with empty widgets: loading it is not an error to report. */
const onQueryError = (error: Error) => {
  if (isNotImplemented(error) || isInvalidDashboardSetting(error)) return;
  showDatabaseError(error);
};

/** An action on a feature that is not ported yet gets one notice, however many times it is tried. */
const onMutationError = (error: Error) => {
  if (isNotImplemented(error)) {
    toast.info(error.message, { id: 'backend-not-implemented' });
    return;
  }
  showDatabaseError(error);
};

export const createAppQueryClient = () =>
  new QueryClient({
    mutationCache: new MutationCache({ onError: onMutationError }),
    queryCache: new QueryCache({ onError: onQueryError }),
    defaultOptions: {
      queries: {
        retry: (failureCount, error) =>
          !isNotImplemented(error) &&
          !isInvalidDashboardSetting(error) &&
          failureCount < 3,
      },
    },
  });

export const queryClient = createAppQueryClient();

// A normal write can close or change a conflict: the count and the marks are read again (spec 012,
// FR-012, FR-013). Not awaited, so a save does not wait for it.
onLocalWrite(() => void queryClient.invalidateQueries({ queryKey: ['conflicts'] }));
