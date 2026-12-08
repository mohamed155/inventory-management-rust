import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type { UserModel } from '@/models/user.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

export const signIn = (username: string, password: string) =>
  backend.signIn(username, password).then(unwrap);

export const createUser = (user: UserModel) =>
  backend.createUser(user).then(unwrap);

export const getUsers = () => backend.getUsers().then(unwrap);

export const updateUser = (id: string, data: Partial<UserModel>) =>
  backend.updateUser(id, data).then(unwrap);

export const deleteUser = (id: string) => backend.deleteUser(id).then(unwrap);

export const getUserByUsername = (username: string) =>
  backend.getUserByUsername(username).then(unwrap);

export const getUsersCount = () => backend.getUsersCount().then(unwrap);

export const logout = () => {
  useCurrentUserStore.setState({ currentUser: null });
  useInventoryStore.getState().clear();
  localStorage.removeItem('user');
  window.location.hash = '/login';
};
