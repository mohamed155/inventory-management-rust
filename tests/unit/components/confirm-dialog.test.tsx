// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import ConfirmDialog from '@/components/dialogs/confirm-dialog.tsx';
import '@/i18n/i18n.ts';

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

function renderConfirm(extra: Partial<Parameters<typeof ConfirmDialog>[0]> = {}) {
  return render(
    <ConfirmDialog
      open
      title="Restore backup?"
      message="This replaces the current data."
      variant="destructive"
      onConfirm={() => {}}
      onCancel={() => {}}
      {...extra}
    />,
  );
}

describe('confirm dialog default labels follow the app language (T124)', () => {
  it('shows English Cancel and Confirm by default', () => {
    renderConfirm();
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Confirm' })).toBeTruthy();
  });

  it('shows Arabic إلغاء and تأكيد by default', async () => {
    await i18n.changeLanguage('ar');
    renderConfirm();
    expect(screen.getByRole('button', { name: 'إلغاء' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'تأكيد' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Confirm' })).toBeNull();
  });

  it('an explicit label still overrides the translated default', async () => {
    await i18n.changeLanguage('ar');
    renderConfirm({ confirmLabel: 'حذف', cancelLabel: 'رجوع' });
    expect(screen.getByRole('button', { name: 'حذف' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'رجوع' })).toBeTruthy();
  });
});
