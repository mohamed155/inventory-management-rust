import { backend } from '@/lib/backend.ts';
import {
  BarChart2,
  DollarSign,
  LayoutDashboard,
  Loader2,
  LogOut,
  MessageCircleQuestion,
  Package,
  Settings,
  ShoppingCart,
  Truck,
  Users,
} from 'lucide-react';
import type React from 'react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';
import { useConflictSummary } from '@/components/conflicts/use-conflicts.ts';
import { Button } from '@/components/ui/button.tsx';
import { cn } from '@/lib/utils.ts';
import { logout } from '@/services/auth.ts';

type UpdateStatus = 'idle' | 'available' | 'downloading' | 'downloaded';

function MenuItem({
  name,
  title,
  icon,
  selected,
  badge,
  onClick,
}: {
  name: string;
  title: string;
  icon: React.ReactNode;
  selected?: boolean;
  badge?: React.ReactNode;
  onClick?: () => void;
}) {
  return (
    <Button
      id={name}
      className={`w-full shadow-none bg-white justify-start font-semibold flex px-3 py-2 hover:bg-primary/10 rounded-md text-primary text-sm align-center mb-1 cursor-pointer transition ${selected ? '!bg-primary !text-white' : ''}`}
      onClick={onClick}
    >
      <div className="me-2 flex justify-center items-center">{icon}</div>
      {title}
      {badge}
    </Button>
  );
}

/** A number to see and a sentence to hear (spec 012, FR-012). */
export function CountBadge({ count, className }: { count: number; className?: string }) {
  const { t } = useTranslation();
  return <>
    <span
      aria-hidden="true"
      className={cn(
        'inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-amber-600 px-1 text-xs text-white',
        className,
      )}
    >
      {count}
    </span>
    {' '}
    <span className="sr-only">{t('conflicts.notice.count', { count })}</span>
  </>;
}

export function SidenavMenuItems({ onItemClick }: { onItemClick?: () => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const summary = useConflictSummary();
  const menuItems = useMemo(
    () => [
      {
        name: 'dashboard',
        title: t('Dashboard'),
        icon: <LayoutDashboard size={18} />,
        onClick: () => navigate('/dashboard'),
      },
      {
        name: 'inventory',
        title: t('Inventory'),
        icon: <Package size={18} />,
        onClick: () => navigate('/inventory'),
      },
      {
        name: 'purchases',
        title: t('Purchases'),
        icon: <ShoppingCart size={18} />,
        onClick: () => navigate('/purchases'),
      },
      {
        name: 'sales',
        title: t('Sales'),
        icon: <DollarSign size={18} />,
        onClick: () => navigate('/sales'),
      },
      {
        name: 'customers',
        title: t('Customers'),
        icon: <Users size={18} />,
        onClick: () => navigate('/customers'),
      },
      {
        name: 'providers',
        title: t('Providers'),
        icon: <Truck size={18} />,
        onClick: () => navigate('/providers'),
      },
      {
        name: 'reports',
        title: t('Reports'),
        icon: <BarChart2 size={18} />,
        onClick: () => navigate('/reports'),
      },
    ],
    [t, navigate],
  );

  // The path only: the conflicts page's filters are words like "inventory".
  const isItemSelected = (name: string) => {
    return window.location.hash.split('?')[0].includes(name.toLowerCase());
  };

  return <>{menuItems.map((item) => (
    <MenuItem
      key={item.name}
      selected={isItemSelected(item.name)}
      {...item}
      onClick={() => {
        item.onClick();
        onItemClick?.();
      }}
    />
  ))}
    {summary?.everHad && (
      <MenuItem
        name="conflicts"
        title={t('conflicts.page.title')}
        icon={<MessageCircleQuestion size={18} />}
        selected={isItemSelected('conflicts')}
        badge={summary.unresolved > 0 && <CountBadge count={summary.unresolved} className="ms-auto" />}
        onClick={() => {
          navigate('/conflicts');
          onItemClick?.();
        }}
      />
    )}
  </>;
}

export function SidenavAccountItems({ onItemClick }: { onItemClick?: () => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();

  return <>
    <MenuItem
      name="settings"
      title={t('Settings')}
      icon={<Settings size={18} />}
      selected={window.location.hash.includes('settings')}
      onClick={() => {
        navigate('/settings');
        onItemClick?.();
      }}
    />
    <Button
      className={cn(
        'w-full', 'shadow-none', 'bg-white', 'justify-start', 'font-semibold',
        'flex', 'px-3', 'py-2', 'hover:bg-red-500/10', 'rounded-md', 'text-red-700',
        'text-sm', 'align-center', 'mb-1', 'cursor-pointer', 'transition',
      )}
      onClick={() => {
        logout();
        onItemClick?.();
      }}
    >
      <div className="me-2 flex justify-center items-center"><LogOut size={18} /></div>
      {t('Logout')}
    </Button>
  </>;
}

function Sidenav() {
  const { t } = useTranslation();
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>('idle');
  const tRef = useRef(t);
  useEffect(() => { tRef.current = t; }, [t]);

  useEffect(() => {
    backend.onUpdateAvailable(() => setUpdateStatus('available'));
    backend.onUpdateDownloaded(() => setUpdateStatus('downloaded'));
    backend.onUpdateError(() => {
      toast.error(tRef.current('Update failed'), {
        description: tRef.current('Check your connection and try again.'),
      });
      setUpdateStatus('available');
    });
  }, []);

  const handleUpdateClick = () => {
    if (updateStatus === 'available') {
      setUpdateStatus('downloading');
      backend.downloadUpdate();
    } else if (updateStatus === 'downloaded') {
      backend.installUpdate();
    }
  };

  return (
    <div className="w-[250px] p-3 h-full flex flex-col justify-between">
      <div>
        <div>
          <SidenavMenuItems />
        </div>
      </div>
      <div>
        {updateStatus !== 'idle' && (
          <div className="mb-2 p-3 bg-primary/10 rounded-md">
            <p className="text-xs text-primary font-semibold mb-2">
              {t('A new version available')}
            </p>
            <Button
              size="sm"
              className="w-full"
              disabled={updateStatus === 'downloading'}
              onClick={handleUpdateClick}
            >
              {updateStatus === 'downloading' && (
                <Loader2 className="animate-spin" />
              )}
              {updateStatus === 'available' && t('Download update')}
              {updateStatus === 'downloading' && t('Downloading...')}
              {updateStatus === 'downloaded' && t('Update now')}
            </Button>
          </div>
        )}
        <SidenavAccountItems />
      </div>
    </div>
  );
}

export default Sidenav;
