import { Outlet, useLocation } from 'react-router';
import { Menu } from 'lucide-react';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import InventorySwitcher from '@/components/inventory-switcher.tsx';
import { MobileNav } from '@/components/mobile-nav.tsx';
import Sidenav, { CountBadge } from '@/components/sidenav.tsx';
import { useConflictSummary } from '@/components/conflicts/use-conflicts.ts';
import { Button } from '@/components/ui/button.tsx';
import { useLinkedRecord } from '@/hooks/use-linked-record.ts';
import { useActiveInventory } from '@/hooks/use-active-inventory.ts';
import { useDataChanged } from '@/hooks/use-data-changed.ts';
import { useMediaQuery } from '@/hooks/use-media-query.ts';
import { useInvalidateOnInventorySwitch } from '@/hooks/use-invalidate-on-inventory-switch.ts';

function Layout() {
  useInvalidateOnInventorySwitch();
  useDataChanged();
  useActiveInventory();
  // A link to an inventory opens it here; only the header's switcher takes it.
  const [linkedInventory, setLinkedInventory] = useState<string>();
  useLinkedRecord(['Inventory'], ({ id }) => setLinkedInventory(id));
  const linked = { editId: linkedInventory, onEditClosed: () => setLinkedInventory(undefined) };
  const isMobile = useMediaQuery('(max-width: 767px)');
  // The menu belongs to the page it was opened on, so whatever leaves that page closes it.
  const location = useLocation();
  const [menuOpenOn, setMenuOpenOn] = useState<string | null>(null);
  const setMenuOpen = (open: boolean) => setMenuOpenOn(open ? location.key : null);
  // Forgotten, not only hidden: Back restores the key it was opened on.
  if (menuOpenOn !== null && menuOpenOn !== location.key) setMenuOpenOn(null);
  const unresolved = useConflictSummary()?.unresolved ?? 0;
  const { t } = useTranslation();

  if (isMobile) {
    return (
      <div className="flex h-full w-full flex-col app-safe-area">
        <header className="grid min-h-14 grid-cols-[1fr_auto_1fr] items-center gap-2 border-b bg-white px-4 py-2 safe-area-top">
          <Button
            variant="ghost"
            size="icon"
            className="relative justify-self-start"
            aria-label={
              unresolved > 0
                ? `${t('menu.open')}, ${t('conflicts.notice.count', { count: unresolved })}`
                : t('menu.open')
            }
            onClick={() => setMenuOpen(true)}
          >
            <Menu />
            {unresolved > 0 && <CountBadge count={unresolved} className="absolute -end-1 -top-1" />}
          </Button>
          <InventorySwitcher variant="header" {...linked} />
        </header>
        <main className="p-3 bg-neutral-100 flex-1 w-full overflow-y-auto overscroll-contain safe-area-bottom">
          <Outlet />
        </main>
        <MobileNav open={menuOpenOn === location.key} onOpenChange={setMenuOpen} />
      </div>
    );
  }

  return (
    <div className="flex h-full w-full">
      <Sidenav />
      <div className="flex flex-col w-full overflow-hidden">
        <div className="flex items-center h-12 px-4 border-b bg-white">
          <InventorySwitcher {...linked} />
        </div>
        <div className="p-5 bg-neutral-100 flex-1 w-full rounded-md overflow-y-auto">
          <Outlet />
        </div>
      </div>
    </div>
  );
}

export default Layout;
