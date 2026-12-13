import { backend, isMobilePlatform } from '@/lib/backend.ts';
import { Minus, Square, SquaresExclude, X } from 'lucide-react';
import type React from 'react';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/animate-ui/components/buttons/button.tsx';

function WindowFrame({ children }: { children: React.ReactNode }) {
  if (isMobilePlatform()) return <>{children}</>;
  return <DesktopWindowFrame>{children}</DesktopWindowFrame>;
}

function DesktopWindowFrame({ children }: { children: React.ReactNode }) {
  const [isMaximized, setIsMaximized] = useState(false);

  const { t } = useTranslation();
  const [platform, setPlatform] = useState<
    'darwin' | 'win32' | 'linux' | 'android' | 'ios'
  >('win32');

  useEffect(() => {
    backend
      .isMaximized()
      .then(setIsMaximized)
      .catch(() => undefined);
    backend.onWindowMaximized(setIsMaximized);
    backend
      .platform()
      .then(setPlatform)
      .catch(() => undefined);
  }, []);

  const closeWindow = () => {
    backend.closeWindow();
  };

  const maximizeWindow = () => {
    backend.maximizeWindow();
  };

  const minimizeWindow = () => {
    backend.minimizeWindow();
  };

  const restoreWindow = () => {
    backend.restoreWindow();
  };

  return (
    <div
      className={`border-4 border-primary w-dvw h-dvh shadow-xl window-${platform} ${isMaximized ? 'maximized' : ''}`}
    >
      <div
        className="h-10 w-full relative window-top-bar flex items-center px-4"
        data-tauri-drag-region
      >
        <h1 className="font-light text-lg inline" data-tauri-drag-region>
          {t('Inventory Manager')}
        </h1>
        <div className="window-controls">
          <div className="before"></div>
          <Button
            type="button"
            className="control minimize"
            onClick={minimizeWindow}
          >
            <Minus />
          </Button>
          <Button
            type="button"
            className="control maximize"
            onClick={isMaximized ? restoreWindow : maximizeWindow}
          >
            {isMaximized ? <SquaresExclude /> : <Square />}
          </Button>
          <Button type="button" className="control close" onClick={closeWindow}>
            <X />
          </Button>
          <div className="after"></div>
        </div>
      </div>
      <div className="window-content">{children}</div>
    </div>
  );
}

export default WindowFrame;
