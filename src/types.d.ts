import type { RowData } from '@tanstack/react-table';

declare module '@tanstack/react-table' {
  interface ColumnMeta<_TData extends RowData, _TValue> {
    filterVariant?: 'text' | 'number' | 'date' | 'select';
    selectOptions?: string[];
  }
}

declare global {
  /** Replaced by Vite at build time with the package.json version (spec 007, FR-021). */
  const __APP_VERSION__: string;
}
