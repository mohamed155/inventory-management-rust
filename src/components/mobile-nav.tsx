import { XIcon } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import InventorySwitcher from '@/components/inventory-switcher.tsx';
import { SidenavAccountItems, SidenavMenuItems } from '@/components/sidenav.tsx';

type MobileNavProps = { open: boolean; onOpenChange: (open: boolean) => void };

export function MobileNav({ open, onOpenChange }: MobileNavProps) {
  const { t } = useTranslation();
  const close = () => onOpenChange(false);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        showCloseButton={false}
        className="max-md:fixed max-md:inset-y-0 max-md:start-0 max-md:end-auto max-md:h-dvh max-md:w-[min(20rem,85vw)] max-md:max-w-none max-md:translate-x-0 max-md:translate-y-0 max-md:rounded-none max-md:p-4 mobile-nav-drawer"
      >
        <DialogHeader className="flex-row items-center justify-between max-md:px-0 max-md:py-0">
          <DialogTitle>{t('Inventory Manager')}</DialogTitle>
          <Button variant="outline" size="icon" aria-label={t('menu.close')} onClick={close}>
            <XIcon />
          </Button>
        </DialogHeader>
        <div className="mobile-nav-inventory"><InventorySwitcher variant="drawer" /></div>
        <nav aria-label={t('menu.open')} className="flex-1 overflow-y-auto">
          <SidenavMenuItems onItemClick={close} />
        </nav>
        <div><SidenavAccountItems onItemClick={close} /></div>
      </DialogContent>
    </Dialog>
  );
}
