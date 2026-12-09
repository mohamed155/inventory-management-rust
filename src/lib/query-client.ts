import { MutationCache, QueryCache, QueryClient } from '@tanstack/react-query';
import i18n from 'i18next';
import { toast } from 'sonner';
import { BackendError } from '@/lib/backend-errors.ts';
import '@/i18n/i18n.ts';

const isNotImplemented = (error: unknown) =>
  error instanceof BackendError && error.code === 'NOT_IMPLEMENTED';

const onRequestError = (error: Error) => {
  if (isNotImplemented(error)) {
    toast.info(error.message, { id: 'backend-not-implemented' });
    return;
  }

  toast.error(i18n.t('Database error'), { description: error.message });
};

export const createAppQueryClient = () =>
  new QueryClient({
    mutationCache: new MutationCache({ onError: onRequestError }),
    queryCache: new QueryCache({ onError: onRequestError }),
    defaultOptions: {
      queries: {
        retry: (failureCount, error) =>
          !isNotImplemented(error) && failureCount < 3,
      },
    },
  });

export const queryClient = createAppQueryClient();
