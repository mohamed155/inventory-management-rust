import { backend } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import type { UserModel } from '@/models/user.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { hydrateDates } from '@/util/hydrate-dates.ts';

export const signIn = (username: string, password: string) =>
  backend.signIn(username, password).then(unwrap).then(hydrateDates);

export const createUser = (user: UserModel) =>
  backend.createUser(user).then(unwrap).then(hydrateDates);

export const getUsers = () =>
  backend.getUsers().then(unwrap).then(hydrateDates);

export const updateUser = (id: string, data: Partial<UserModel>) =>
  backend.updateUser(id, data).then(unwrap).then(hydrateDates);

export const deleteUser = (id: string) =>
  backend.deleteUser(id).then(unwrap).then(hydrateDates);

export const getUserByUsername = (username: string) =>
  backend.getUserByUsername(username).then(unwrap).then(hydrateDates);

export const getUsersCount = () => backend.getUsersCount().then(unwrap);

export const logout = () => {
  useCurrentUserStore.setState({ currentUser: null });
  useInventoryStore.getState().clear();
  localStorage.removeItem('user');
  window.location.hash = '/login';
};
