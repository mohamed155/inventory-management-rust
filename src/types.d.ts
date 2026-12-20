import type { RowData } from '@tanstack/react-table';

declare module '@tanstack/react-table' {
  interface ColumnMeta<_TData extends RowData, _TValue> {
    filterVariant?: 'text' | 'number' | 'date' | 'select';
    selectOptions?: string[];
    mobile?: 'primary' | 'secondary' | 'hidden';
  }
}

declare global {
  /** Replaced by Vite at build time with the package.json version (spec 007, FR-021). */
  const __APP_VERSION__: string;

  /** Spec 009 research R16: the platform this build is for, set by the Tauri CLI or the mobile scripts. */
  interface ImportMetaEnv {
    readonly TAURI_ENV_PLATFORM?: string;
    readonly VITE_PLATFORM?: string;
  }
}
