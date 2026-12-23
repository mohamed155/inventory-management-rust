import { beforeEach, describe, expect, it, vi } from 'vitest';
import { RouterContextProvider } from 'react-router';
import type { LoaderFunctionArgs, RouteObject } from 'react-router';
import { stubBackend } from '../setup/backend.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const { routeConfig } = vi.hoisted(() => ({
  routeConfig: { value: [] as unknown[] },
}));

vi.mock('react-router', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-router')>();
  return {
    ...actual,
    createHashRouter: (routes: unknown[]) => {
      routeConfig.value = routes;
      return {} as ReturnType<typeof actual.createHashRouter>;
    },
  };
});

// Importing the app router captures the actual route objects and loaders below.
import '@/router.tsx';

const currentUser = {
  id: 'user-1',
  firstname: 'Amina',
  lastname: 'Admin',
  username: 'amina',
  role: 'admin',
};

const getLoader = (path: string) => {
  const routePath = path === '/' ? '/' : path.slice(1);
  const route = (routeConfig.value as RouteObject[]).find(
    (candidate) => candidate.path === routePath,
  );
  if (!route || typeof route.loader !== 'function') {
    throw new Error(`No route loader registered for ${path}`);
  }
  return route.loader;
};

const runLoader = (path: string) => {
  const url = new URL(`http://localhost${path}`);
  return getLoader(path)({
    request: new Request(url),
    url,
    pattern: path,
    params: {},
    context: new RouterContextProvider(),
  } as LoaderFunctionArgs);
};

const expectRedirectTo = (result: unknown, path: string) => {
  expect(result).toBeInstanceOf(Response);
  expect((result as Response).status).toBe(302);
  expect((result as Response).headers.get('Location')).toBe(path);
  expect((result as Response).headers.get('X-Remix-Replace')).toBe('true');
};

describe('router loaders', () => {
  beforeEach(() => {
    localStorage.clear();
    useCurrentUserStore.setState({ currentUser: null });
    useInventoryStore.setState({ activeInventoryId: null });
    stubBackend();
  });

  describe('signup loader', () => {
    it('sends a signed-in user to the dashboard without checking the user count', async () => {
      useCurrentUserStore.setState({ currentUser });
      const getUsersCount = vi.fn().mockResolvedValue({ success: true, data: 3 });
      stubBackend({ getUsersCount });

      expectRedirectTo(await runLoader('/signup'), '/dashboard');
      expect(getUsersCount).not.toHaveBeenCalled();
    });

    it('sends an unsigned user to login when users already exist', async () => {
      const getUsersCount = vi.fn().mockResolvedValue({ success: true, data: 2 });
      stubBackend({ getUsersCount });

      expectRedirectTo(await runLoader('/signup'), '/login');
      expect(getUsersCount).toHaveBeenCalledTimes(1);
    });

    it('renders signup when there are no users', async () => {
      const getUsersCount = vi.fn().mockResolvedValue({ success: true, data: 0 });
      stubBackend({ getUsersCount });

      expect(await runLoader('/signup')).toBeNull();
      expect(getUsersCount).toHaveBeenCalledTimes(1);
    });
  });

  describe('login loader', () => {
    it('sends a signed-in user to the dashboard without checking the user count', async () => {
      useCurrentUserStore.setState({ currentUser });
      const getUsersCount = vi.fn().mockResolvedValue({ success: true, data: 3 });
      stubBackend({ getUsersCount });

      expectRedirectTo(await runLoader('/login'), '/dashboard');
      expect(getUsersCount).not.toHaveBeenCalled();
    });

    it('sends an unsigned user to signup when there are no users', async () => {
      const getUsersCount = vi.fn().mockResolvedValue({ success: true, data: 0 });
      stubBackend({ getUsersCount });

      expectRedirectTo(await runLoader('/login'), '/signup');
      expect(getUsersCount).toHaveBeenCalledTimes(1);
    });

    it('renders login when users exist', async () => {
      const getUsersCount = vi.fn().mockResolvedValue({ success: true, data: 2 });
      stubBackend({ getUsersCount });

      expect(await runLoader('/login')).toBeNull();
      expect(getUsersCount).toHaveBeenCalledTimes(1);
    });
  });

  describe('root loader', () => {
    it('sends an unsigned user to login without loading inventories', async () => {
      const getAllInventories = vi.fn();
      stubBackend({ getAllInventories });

      expectRedirectTo(await runLoader('/'), '/login');
      expect(getAllInventories).not.toHaveBeenCalled();
    });

    it('creates and selects the default inventory when none exist', async () => {
      useCurrentUserStore.setState({ currentUser });
      const getAllInventories = vi.fn().mockResolvedValue({ success: true, data: [] });
      const createInventory = vi.fn().mockResolvedValue({
        success: true,
        data: {
          id: 'created-inventory',
          name: 'المخزن الرئيسي',
          createdAt: new Date('2026-01-01T00:00:00.000Z'),
          updatedAt: new Date('2026-01-01T00:00:00.000Z'),
        },
      });
      stubBackend({ getAllInventories, createInventory });

      expect(await runLoader('/')).toBeNull();
      expect(getAllInventories).toHaveBeenCalledTimes(1);
      expect(createInventory).toHaveBeenCalledWith('المخزن الرئيسي', null, currentUser.id);
      expect(useInventoryStore.getState().activeInventoryId).toBe('created-inventory');
    });

    it('selects the first inventory when the remembered inventory no longer exists', async () => {
      useCurrentUserStore.setState({ currentUser });
      useInventoryStore.setState({ activeInventoryId: 'deleted-inventory' });
      const getAllInventories = vi.fn().mockResolvedValue({
        success: true,
        data: [
          {
            id: 'oldest-inventory',
            name: 'First',
            createdAt: new Date('2026-01-01T00:00:00.000Z'),
            updatedAt: new Date('2026-01-01T00:00:00.000Z'),
          },
          {
            id: 'another-inventory',
            name: 'Second',
            createdAt: new Date('2026-01-02T00:00:00.000Z'),
            updatedAt: new Date('2026-01-02T00:00:00.000Z'),
          },
        ],
      });
      const createInventory = vi.fn();
      stubBackend({ getAllInventories, createInventory });

      expect(await runLoader('/')).toBeNull();
      expect(getAllInventories).toHaveBeenCalledTimes(1);
      expect(createInventory).not.toHaveBeenCalled();
      expect(useInventoryStore.getState().activeInventoryId).toBe('oldest-inventory');
    });
  });
});
