import { describe, expect, it, vi } from 'vitest';

import '@/i18n/i18n.ts';
import { backend } from '@/lib/backend.ts';
import i18n from 'i18next';

describe('localized native window title', () => {
  it('updates the native title when the language changes', async () => {
    const setWindowTitle = vi.spyOn(backend, 'setWindowTitle');

    await i18n.changeLanguage('en');
    expect(setWindowTitle).toHaveBeenCalledWith('Inventory Management System');

    setWindowTitle.mockClear();
    await i18n.changeLanguage('ar');
    expect(setWindowTitle).toHaveBeenCalledWith('نظام إدارة المخزون');
    setWindowTitle.mockRestore();
  });
});
