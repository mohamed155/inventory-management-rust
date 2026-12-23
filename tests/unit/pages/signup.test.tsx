// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { BackendError, type BackendErrorCode } from '@/lib/backend-errors.ts';
import Signup from '@/pages/signup.tsx';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

const backendError = (code: BackendErrorCode, message: string) =>
  Object.assign(new BackendError(code), { message });

const submitSignup = () => {
  const setValue = (name: string, value: string) =>
    fireEvent.change(document.querySelector(`input[name="${name}"]`)!, {
      target: { value },
    });
  setValue('firstname', 'First');
  setValue('lastname', 'Last');
  setValue('username', 'duplicate');
  setValue('password', 'password123');
  setValue('confirmPassword', 'password123');
  fireEvent.submit(document.querySelector('form')!);
};

afterEach(() => cleanup());

describe('signup backend errors', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
  });

  it('shows the username field message for USERNAME_TAKEN', async () => {
    stubBackend({
      createUser: vi
        .fn()
        .mockRejectedValue(backendError('USERNAME_TAKEN', 'Conflict')),
    });
    render(
      <MemoryRouter>
        <Signup />
      </MemoryRouter>,
    );
    submitSignup();
    expect(
      await screen.findByText(
        i18n.t('Username is already taken, please use another username'),
      ),
    ).toBeTruthy();
  });

  it('keeps the current silent behavior for other backend errors', async () => {
    const mock = stubBackend({
      createUser: vi
        .fn()
        .mockRejectedValue(
          backendError('DATABASE', 'Database error involving username'),
        ),
    });
    render(
      <MemoryRouter>
        <Signup />
      </MemoryRouter>,
    );
    submitSignup();
    await waitFor(() => expect(mock.createUser).toHaveBeenCalledOnce());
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

describe('fresh-install backup restore', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
  });

  it('asks only for the backup password and restores with no admin credentials when there are no users', async () => {
    const backend = stubBackend({
      getUsersCount: vi.fn().mockResolvedValue({ success: true, data: 0 }),
      restoreBackup: vi.fn().mockResolvedValue({ success: true, data: { status: 'restored', counts: {} } }),
    });
    render(<MemoryRouter><Signup /></MemoryRouter>);
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('backup.restoreFromBackup') }));
    const password = await screen.findByLabelText(i18n.t('backup.password'));
    expect(screen.queryByLabelText(i18n.t('backup.adminPassword'))).toBeNull();
    fireEvent.change(password, { target: { value: 'backup-pass' } });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('backup.restore') }));
    await waitFor(() => expect(backend.restoreBackup).toHaveBeenCalledWith(null, 'backup-pass'));
    await waitFor(() => expect(backend.adoptDeviceCurrency).toHaveBeenCalledOnce());
  });

  it('does not offer backup restore when users already exist', async () => {
    stubBackend({ getUsersCount: vi.fn().mockResolvedValue({ success: true, data: 1 }) });
    render(<MemoryRouter><Signup /></MemoryRouter>);
    await waitFor(() => expect(screen.queryByRole('button', { name: i18n.t('backup.restoreFromBackup') })).toBeNull());
  });
});
