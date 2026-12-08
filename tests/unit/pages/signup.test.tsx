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
