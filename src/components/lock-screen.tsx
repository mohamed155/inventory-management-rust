import { useEffect, useId, useState, type FormEvent } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { Input } from '@/components/ui/input.tsx';
import { Label } from '@/components/ui/label.tsx';
import { isMobilePlatform } from '@/lib/backend.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import { signIn, unlockSession } from '@/services/auth.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useLockStore } from '@/store/lock.store.ts';

export function LockScreen() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const locked = useLockStore((state) => state.locked);
  const currentUser = useCurrentUserStore((state) => state.currentUser);
  const [otherUserMode, setOtherUserMode] = useState(false);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState('');
  const [pending, setPending] = useState(false);
  const [unfinishedForm, setUnfinishedForm] = useState(false);
  const usernameId = useId();
  const passwordId = useId();

  const chooseMode = (other: boolean) => {
    setOtherUserMode(other);
    setUsername('');
    setPassword('');
    setError('');
  };

  // Only form dialogs carry `data-form-dialog`. Invoice, details and filter dialogs do not, so they never
  // trigger the unfinished-form message.
  useEffect(() => {
    if (!locked) return;
    setUnfinishedForm(
      document.querySelector('[role="dialog"][data-form-dialog]') !== null,
    );
  }, [locked]);

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (pending || !currentUser || (otherUserMode && !username)) return;
    setError('');
    // The answer belongs to this form, so the form stays until it arrives.
    setPending(true);
    try {
      // By id for the signed-in user, whose username may have changed since (spec 012, FR-061).
      const user = otherUserMode
        ? await signIn(username, password)
        : await unlockSession(currentUser.id, password);
      if (!user) {
        setError(t('lock.wrongPassword'));
        return;
      }
      if (user.id === currentUser?.id) {
        useLockStore.getState().unlock();
      } else {
        useCurrentUserStore.getState().setCurrentUser(user);
        queryClient.clear();
        useLockStore.getState().switchUser();
      }
      // This component stays mounted, so the next lock must not open on the other-user form.
      chooseMode(false);
    } catch (error) {
      const explained =
        error instanceof BackendError &&
        (error.code === 'SIGN_IN_BLOCKED' || error.code === 'USERNAME_HELD');
      setError(explained ? error.message : t('lock.wrongPassword'));
    } finally {
      setPending(false);
    }
  };

  if (!isMobilePlatform() || !locked || !currentUser) return null;

  return (
    <Dialog open onOpenChange={() => {}}>
      <DialogContent
        id="lock-screen-dialog"
        showCloseButton={false}
        onEscapeKeyDown={(event) => event.preventDefault()}
        onPointerDownOutside={(event) => event.preventDefault()}
        onInteractOutside={(event) => event.preventDefault()}
        style={{
          inset: 0,
          transform: 'none',
          maxWidth: 'none',
          width: '100%',
          height: '100dvh',
          borderRadius: 0,
          border: 0,
          backgroundColor: 'var(--background)',
          zIndex: 100,
        }}
        className="fixed z-[100] grid content-center gap-6 overflow-y-auto p-6"
      >
        <DialogHeader>
          <DialogTitle>{t('lock.title')}</DialogTitle>
        </DialogHeader>
        {!otherUserMode && (
          <p>{`${currentUser.firstname} ${currentUser.lastname}`}</p>
        )}
        {unfinishedForm && <p>{t('lock.unfinishedForm')}</p>}
        <form onSubmit={(event) => void submit(event)} className="mx-auto flex w-full max-w-sm flex-col gap-4">
          {otherUserMode && (
            <div className="flex flex-col gap-2">
              <Label htmlFor={usernameId}>{t('Username')}</Label>
              <Input
                id={usernameId}
                autoComplete="username"
                value={username}
                onChange={(event) => setUsername(event.target.value)}
              />
            </div>
          )}
          <div className="flex flex-col gap-2">
            <Label htmlFor={passwordId}>{t('lock.password')}</Label>
            <Input
              id={passwordId}
              autoComplete="current-password"
              autoFocus
              type="password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
          </div>
          {error && <p role="alert" className="text-destructive">{error}</p>}
          <Button type="submit" disabled={pending}>{t('lock.unlock')}</Button>
          <Button type="button" variant="outline" disabled={pending} onClick={() => chooseMode(!otherUserMode)}>
            {otherUserMode ? t('lock.back') : t('lock.otherUser')}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}
