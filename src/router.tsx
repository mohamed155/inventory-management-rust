import { createHashRouter, RouterProvider, replace } from 'react-router';
import Layout from '@/layout.tsx';
import Conflicts from '@/pages/conflicts.tsx';
import Customers from '@/pages/customers.tsx';
import Dashboard from '@/pages/dashboard.tsx';
import Inventory from '@/pages/inventory.tsx';
import Login from '@/pages/login.tsx';
import Providers from '@/pages/providers.tsx';
import Reports from '@/pages/reports.tsx';
import Purchases from '@/pages/purchases.tsx';
import Sales from '@/pages/sales.tsx';
import Settings from '@/pages/settings.tsx';
import Signup from '@/pages/signup.tsx';
import { getUsersCount } from '@/services/auth.ts';
import { getConflictSummary } from '@/services/conflicts.ts';
import { queryClient } from '@/lib/query-client.ts';
import {
  createInventory,
  getAllInventories,
  inventoryKeys,
} from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

export const router = createHashRouter([
  {
    path: 'signup',
    element: <Signup />,
    loader: async () => {
      const currentUser = useCurrentUserStore.getState().currentUser;
      if (currentUser) {
        return replace('/dashboard');
      }
      const usersCount = await getUsersCount();
      if (usersCount > 0) {
        return replace('/login');
      }
      return null;
    },
  },
  {
    path: 'login',
    element: <Login />,
    loader: async () => {
      const currentUser = useCurrentUserStore.getState().currentUser;
      if (currentUser) {
        return replace('/dashboard');
      }
      const usersCount = await getUsersCount();
      if (usersCount === 0) {
        return replace('/signup');
      }
      return null;
    },
  },
  {
    path: '/',
    element: <Layout />,
    loader: async () => {
      const currentUser = useCurrentUserStore.getState().currentUser;
      if (!currentUser) {
        return replace('/login');
      }

      const inventories = await getAllInventories();
      const { activeInventoryId, setActiveInventoryId } = useInventoryStore.getState();

      if (inventories.length === 0) {
        const created = await createInventory('المخزن الرئيسي');
        setActiveInventoryId(created.id);
        inventories.push(created);
      } else if (!activeInventoryId || !inventories.some((inv) => inv.id === activeInventoryId)) {
        setActiveInventoryId(inventories[0].id);
      }
      // The pages read the currency from here on their first render.
      queryClient.setQueryData(inventoryKeys.all, inventories);

      return null;
    },
    children: [
      {
        index: true,
        loader: async () => {
          const currentUser = useCurrentUserStore.getState().currentUser;
          if (currentUser) {
            return replace('/dashboard');
          }
          const usersCount = await getUsersCount();
          return replace(usersCount ? '/login' : '/signup');
        },
        element: null,
      },
      {
        path: 'dashboard',
        element: <Dashboard />,
      },
      {
        path: 'inventory',
        element: <Inventory />,
      },
      {
        path: 'purchases',
        element: <Purchases />,
      },
      {
        path: 'sales',
        element: <Sales />,
      },
      {
        path: 'customers',
        element: <Customers />,
      },
      {
        path: 'providers',
        element: <Providers />,
      },
      {
        path: 'reports',
        element: <Reports />,
      },
      {
        path: 'settings',
        element: <Settings />,
      },
      {
        path: 'conflicts',
        element: <Conflicts />,
        // Changing a filter only changes the search, and must not leave the page if a read fails.
        shouldRevalidate: ({ currentUrl, nextUrl, defaultShouldRevalidate }) =>
          currentUrl.pathname !== nextUrl.pathname && defaultShouldRevalidate,
        // The page does not exist for a shop that never had a conflict (spec 012, FR-015).
        loader: async () => {
          const currentUser = useCurrentUserStore.getState().currentUser;
          if (!currentUser) {
            return replace('/login');
          }
          const everHad = await getConflictSummary(currentUser.id).then(
            (summary) => summary.everHad,
            () => false,
          );
          return everHad ? null : replace('/dashboard');
        },
      },
    ],
  },
]);

function Router() {
  return <RouterProvider router={router} />;
}

export default Router;
