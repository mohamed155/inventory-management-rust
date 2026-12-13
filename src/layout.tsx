import { Outlet } from 'react-router';
import { Menu } from 'lucide-react';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import InventorySwitcher from '@/components/inventory-switcher.tsx';
import { MobileNav } from '@/components/mobile-nav.tsx';
import Sidenav from '@/components/sidenav.tsx';
import { Button } from '@/components/ui/button.tsx';
import { useMediaQuery } from '@/hooks/use-media-query.ts';
import { useInvalidateOnInventorySwitch } from '@/hooks/use-invalidate-on-inventory-switch.ts';

function Layout() {
  useInvalidateOnInventorySwitch();
  const isMobile = useMediaQuery('(max-width: 767px)');
  const [menuOpen, setMenuOpen] = useState(false);
  const { t } = useTranslation();

  if (isMobile) {
    return (
      <div className="flex h-full w-full flex-col app-safe-area">
        <header className="flex min-h-12 items-center gap-2 border-b bg-white px-3 safe-area-top">
          <Button variant="ghost" size="icon" aria-label={t('menu.open')} onClick={() => setMenuOpen(true)}>
            <Menu />
          </Button>
          <InventorySwitcher />
        </header>
        <main className="p-3 bg-neutral-100 flex-1 w-full overflow-y-auto safe-area-bottom">
          <Outlet />
        </main>
        <MobileNav open={menuOpen} onOpenChange={setMenuOpen} />
      </div>
    );
  }

  return (
    <div className="flex h-full w-full">
      <Sidenav />
      <div className="flex flex-col w-full overflow-hidden">
        <div className="flex items-center h-12 px-4 border-b bg-white">
          <InventorySwitcher />
        </div>
        <div className="p-5 bg-neutral-100 flex-1 w-full rounded-md overflow-y-auto">
          <Outlet />
        </div>
      </div>
    </div>
  );
}

export default Layout;
