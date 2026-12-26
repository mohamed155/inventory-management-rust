import type { NewUser, SafeUser, UserUpdate } from '@/lib/backend.ts';

export type UserRole = 'admin' | 'assistant';
export type UserModel = NewUser & { id?: string };
export type UserUpdateModel = UserUpdate;
export type UserWithDates = Omit<SafeUser, 'createdAt' | 'updatedAt'> & {
  createdAt: Date;
  updatedAt: Date;
};
export type CurrentUser = Omit<
  UserWithDates,
  'createdAt' | 'updatedAt' | 'signInBlocked' | 'heldUsername'
>;
