import { backend } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import type { UserModel } from '@/models/user.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { hydrateDates } from '@/util/hydrate-dates.ts';
import { afterWrite } from '@/lib/local-writes.ts';

const currentUserId = () => useCurrentUserStore.getState().currentUser?.id ?? '';

export const signIn = (username: string, password: string) =>
  backend.signIn(username, password).then(unwrap).then(hydrateDates);

export const unlockSession = (userId: string, password: string) =>
  backend.unlockSession(userId, password).then(unwrap).then(hydrateDates);

export const createUser = (user: UserModel) =>
  backend
    // The first account is made before anyone is signed in; the backend expects null then.
    .createUser(user, useCurrentUserStore.getState().currentUser?.id ?? null)
    .then(unwrap)
    .then(afterWrite)
    .then(hydrateDates);

export const getUsers = () =>
  backend.getUsers().then(unwrap).then(hydrateDates);

export const updateUser = (id: string, data: Partial<UserModel>) =>
  backend.updateUser(id, data, currentUserId()).then(unwrap).then(afterWrite).then(hydrateDates);

export const deleteUser = (id: string) =>
  backend.deleteUser(id, currentUserId()).then(unwrap).then(afterWrite).then(hydrateDates);

export const getUserByUsername = (username: string) =>
  backend.getUserByUsername(username).then(unwrap).then(hydrateDates);

export const getUsersCount = () => backend.getUsersCount().then(unwrap);

export const logout = () => {
  useCurrentUserStore.setState({ currentUser: null });
  useInventoryStore.getState().clear();
  localStorage.removeItem('user');
  window.location.hash = '/login';
};
