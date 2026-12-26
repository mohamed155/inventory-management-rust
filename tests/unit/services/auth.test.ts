import { useCurrentUserStore } from '@/store/user.store.ts';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';

const ok = <T>(data: T) => ({ success: true as const, data });

afterEach(() => {
  vi.unstubAllGlobals();
});

beforeEach(() => {
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
});

afterEach(() => {
  useCurrentUserStore.setState({ currentUser: null });
});

describe('signIn service', () => {
  it('delegates to backend.signIn with correct args', async () => {
    const user = { id: '1', username: 'test' };
    const mock = stubBackend({
      signIn: vi.fn().mockResolvedValue(ok(user)),
    });

    const { signIn } = await import('../../../src/services/auth.ts');
    const result = await signIn('test', 'pass');

    expect(mock.signIn).toHaveBeenCalledOnce();
    expect(mock.signIn).toHaveBeenCalledWith('test', 'pass');
    expect(result).toEqual(user);
  });
});

describe('unlockSession service', () => {
  it('delegates to backend.unlockSession with the user id', async () => {
    const user = { id: '1', username: 'test' };
    const mock = stubBackend({
      unlockSession: vi.fn().mockResolvedValue(ok(user)),
    });

    const { unlockSession } = await import('../../../src/services/auth.ts');
    const result = await unlockSession('1', 'pass');

    expect(mock.unlockSession).toHaveBeenCalledWith('1', 'pass');
    expect(result).toEqual(user);
  });
});

describe('createUser service', () => {
  it('delegates to backend.createUser with the user object', async () => {
    const newUser = { id: '2', username: 'newuser' };
    const mock = stubBackend({
      createUser: vi.fn().mockResolvedValue(ok(newUser)),
    });

    const { createUser } = await import('../../../src/services/auth.ts');
    const payload = { username: 'newuser', password: 'pass' } as any;
    const result = await createUser(payload);

    expect(mock.createUser).toHaveBeenCalledOnce();
    expect(mock.createUser).toHaveBeenCalledWith(payload, 'user-1');
    expect(result).toEqual(newUser);
  });
});

describe('createUser service before sign-in', () => {
  it('sends a null acting user for the first account', async () => {
    useCurrentUserStore.setState({ currentUser: null });
    const mock = stubBackend({ createUser: vi.fn().mockResolvedValue(ok({})) });

    const { createUser } = await import('../../../src/services/auth.ts');
    await createUser({} as never);

    expect(mock.createUser).toHaveBeenCalledWith({}, null);
  });
});

describe('getUserByUsername service', () => {
  it('delegates to backend.getUserByUsername', async () => {
    const mock = stubBackend({
      getUserByUsername: vi.fn().mockResolvedValue(ok(null)),
    });

    const { getUserByUsername } = await import('../../../src/services/auth.ts');
    await getUserByUsername('someuser');

    expect(mock.getUserByUsername).toHaveBeenCalledWith('someuser');
  });
});

describe('getUsersCount service', () => {
  it('delegates to backend.getUsersCount with no args', async () => {
    const mock = stubBackend({
      getUsersCount: vi.fn().mockResolvedValue(ok(5)),
    });

    const { getUsersCount } = await import('../../../src/services/auth.ts');
    const result = await getUsersCount();

    expect(mock.getUsersCount).toHaveBeenCalledOnce();
    expect(result).toBe(5);
  });
});

describe('auth service dates', () => {
  const createdAt = '2026-12-01T10:00:00.000Z';
  const updatedAt = '2026-12-02T11:30:00.000Z';
  const user = { id: '1', username: 'test', createdAt, updatedAt };

  it('converts user dates for signIn, including null results', async () => {
    stubBackend({ signIn: vi.fn().mockResolvedValue(ok(user)) });
    const { signIn } = await import('../../../src/services/auth.ts');
    const result = await signIn('test', 'pass');
    const converted = result as unknown as { createdAt: Date; updatedAt: Date };
    expect(converted.createdAt).toBeInstanceOf(Date);
    expect(converted.updatedAt).toBeInstanceOf(Date);
    expect(converted.createdAt).toEqual(new Date(createdAt));

    stubBackend({ signIn: vi.fn().mockResolvedValue(ok(null)) });
    await expect(signIn('missing', 'pass')).resolves.toBeNull();

    stubBackend({ getUserByUsername: vi.fn().mockResolvedValue(ok(null)) });
    const { getUserByUsername } = await import('../../../src/services/auth.ts');
    await expect(getUserByUsername('missing')).resolves.toBeNull();
  });

  it('converts user dates in lists and mutations', async () => {
    const mock = stubBackend({
      getUsers: vi.fn().mockResolvedValue(ok([user])),
      createUser: vi.fn().mockResolvedValue(ok(user)),
      updateUser: vi.fn().mockResolvedValue(ok(user)),
      deleteUser: vi.fn().mockResolvedValue(ok(user)),
      getUserByUsername: vi.fn().mockResolvedValue(ok(user)),
    });
    const auth = await import('../../../src/services/auth.ts');
    const results = await Promise.all([
      auth.getUsers(),
      auth.createUser({} as never),
      auth.updateUser('1', {}),
      auth.deleteUser('1'),
      auth.getUserByUsername('test'),
    ]);
    const allUsers = results.flatMap((result) =>
      Array.isArray(result) ? result : result ? [result] : [],
    );
    expect(allUsers).toHaveLength(5);
    expect(
      allUsers.every((result) => {
        const dates = result as unknown as {
          createdAt: unknown;
          updatedAt: unknown;
        };
        return (
          dates.createdAt instanceof Date && dates.updatedAt instanceof Date
        );
      }),
    ).toBe(true);
    expect(mock.getUsers).toHaveBeenCalledOnce();
    expect(mock.createUser).toHaveBeenCalledWith({}, 'user-1');
    expect(mock.updateUser).toHaveBeenCalledWith('1', {}, 'user-1');
    expect(mock.deleteUser).toHaveBeenCalledWith('1', 'user-1');
    expect(mock.getUserByUsername).toHaveBeenCalledWith('test');
  });
});
