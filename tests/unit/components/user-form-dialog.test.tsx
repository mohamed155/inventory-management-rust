// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { toast } from 'sonner';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { BackendError, type BackendErrorCode } from '@/lib/backend-errors.ts';
import UserFormDialog from '@/components/settings/user-management/user-form-dialog.tsx';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

vi.mock('sonner', () => ({ toast: vi.fn() }));

const backendError = (code: BackendErrorCode, message: string) =>
  Object.assign(new BackendError(code), { message });

const submitUserForm = () => {
  const setValue = (name: string, value: string) =>
    fireEvent.change(document.querySelector(`input[name="${name}"]`)!, {
      target: { value },
    });
  setValue('firstname', 'First');
  setValue('lastname', 'Last');
  setValue('username', 'duplicate');
  setValue('password', 'password123');
  fireEvent.click(screen.getByRole('button', { name: i18n.t('Save') }));
};

afterEach(() => cleanup());

describe('user form backend errors', () => {
  beforeEach(async () => {
    vi.clearAllMocks();
    await i18n.changeLanguage('en');
  });

  it('shows the username field message for USERNAME_TAKEN', async () => {
    stubBackend({
      createUser: vi
        .fn()
        .mockRejectedValue(backendError('USERNAME_TAKEN', 'Conflict')),
    });
    render(<UserFormDialog open onClose={vi.fn()} onSuccess={vi.fn()} />);
    expect(screen.getByRole('button', { name: i18n.t('Save') }).closest('[data-slot="dialog-footer"]')).not.toBeNull();
    expect(screen.getByRole('button', { name: i18n.t('Cancel') }).closest('[data-slot="dialog-footer"]')).not.toBeNull();
    submitUserForm();
    expect(
      await screen.findByText(
        i18n.t('Username is already taken, please use another username'),
      ),
    ).toBeTruthy();
    expect(toast).not.toHaveBeenCalled();
  });

  it('shows the translated toast for other backend errors without marking username invalid', async () => {
    const mock = stubBackend({
      createUser: vi
        .fn()
        .mockRejectedValue(
          backendError('DATABASE', 'Database error involving username'),
        ),
    });
    const error = backendError('DATABASE', 'Database error involving username');
    render(<UserFormDialog open onClose={vi.fn()} onSuccess={vi.fn()} />);
    submitUserForm();
    await waitFor(() => expect(mock.createUser).toHaveBeenCalledOnce());
    await waitFor(() => expect(toast).toHaveBeenCalledWith(error.message));
    expect(
      document
        .querySelector('input[name="username"]')
        ?.getAttribute('aria-invalid'),
    ).toBe('false');
    expect(
      screen.queryByText(
        i18n.t('Username is already taken, please use another username'),
      ),
    ).toBeNull();
  });
});
