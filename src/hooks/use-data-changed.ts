import { useQueryClient } from '@tanstack/react-query';
import { useEffect } from 'react';
import { toast } from 'sonner';
import { backend } from '@/lib/backend.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import { unwrap } from '@/lib/ipc.ts';
import { logout } from '@/services/auth.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

/**
 * Reads the signed-in user again (spec 011, FR-048): a demotion takes effect in an open session, and a
 * user who is blocked or deleted is signed out. A held username alone does not block an open session
 * (spec 012, FR-061); the stored username is taken. A user that cannot be read stays signed in.
 */
export async function refreshSession() {
  const id = useCurrentUserStore.getState().currentUser?.id;
  if (!id) return;
  let fresh;
  try {
    fresh = unwrap(await backend.getUserById(id));
  } catch {
    return;
  }
  const { currentUser, setCurrentUser } = useCurrentUserStore.getState();
  if (currentUser?.id !== id) return;
  if (!fresh || fresh.signInBlocked) {
    if (fresh) toast(new BackendError('SIGN_IN_BLOCKED').message);
    logout();
    return;
  }
  const { firstname, lastname, username, role } = fresh;
  if (
    firstname !== currentUser.firstname ||
    lastname !== currentUser.lastname ||
    username !== currentUser.username ||
    role !== currentUser.role
  ) {
    setCurrentUser({ ...currentUser, firstname, lastname, username, role });
  }
}

/**
 * Spec 011 FR-006: refreshes every query when the backend reports changed data (research R14), and the
 * signed-in user then and at the start.
 */
export function useDataChanged() {
  const queryClient = useQueryClient();

  useEffect(() => {
    void refreshSession();
    return backend.onDataChanged(() => {
      void queryClient.invalidateQueries();
      void refreshSession();
    });
  }, [queryClient]);
}
