import { createContext, type ReactNode, useContext, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import ConfirmDialog from '@/components/dialogs/confirm-dialog.tsx';

type ConfirmOptions = {
  title?: string;
  message?: string;
  variant?: 'default' | 'secondary' | 'destructive';
  confirmLabel?: string;
  cancelLabel?: string;
};

type Question = {
  id: number;
  options: ConfirmOptions;
  resolve: (answer: boolean) => void;
};

/** `current` stays after closing, so the dialog keeps its text while it animates out. */
type Queue = { current: Question | null; open: boolean; waiting: Question[] };

type ConfirmContextType = {
  confirm: (options: ConfirmOptions | string) => Promise<boolean>;
};

const ConfirmContext = createContext<ConfirmContextType | null>(null);

// biome-ignore lint/style/noNonNullAssertion: This must not to be undefined
export const useConfirm = () => useContext(ConfirmContext)!;

export function ConfirmProvider({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const [{ current, open }, setQueue] = useState<Queue>({
    current: null,
    open: false,
    waiting: [],
  });
  const lastId = useRef(0);

  // A question asked while another is shown waits for it (FR-003).
  const confirm = (opts: ConfirmOptions | string) => {
    return new Promise<boolean>((resolve) => {
      lastId.current += 1;
      const question: Question = {
        id: lastId.current,
        options:
          typeof opts === 'string'
            ? { message: opts, title: t('Confirmation'), variant: 'default' }
            : opts,
        resolve,
      };
      setQueue((queue) =>
        queue.open
          ? { ...queue, waiting: [...queue.waiting, question] }
          : { current: question, open: true, waiting: [] },
      );
    });
  };

  const answer = (value: boolean) => {
    if (!current) return;
    current.resolve(value);
    setQueue((queue) => {
      // A second click on a question already answered must not answer the next one.
      if (queue.current?.id !== current.id) return queue;
      const [next, ...rest] = queue.waiting;
      return next ? { current: next, open: true, waiting: rest } : { ...queue, open: false };
    });
  };

  const options = current?.options;

  return (
    <ConfirmContext.Provider value={{ confirm }}>
      {children}

      {/* The key gives each question a new dialog, so focus doesn't stay on the button just used. */}
      <ConfirmDialog
        key={current?.id ?? 0}
        open={open}
        title={options?.title || t('Confirmation')}
        message={options?.message || ''}
        onConfirm={() => answer(true)}
        onCancel={() => answer(false)}
        variant={options?.variant || 'default'}
        confirmLabel={options?.confirmLabel}
        cancelLabel={options?.cancelLabel}
      />
    </ConfirmContext.Provider>
  );
}
