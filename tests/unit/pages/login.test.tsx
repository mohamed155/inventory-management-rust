// @vitest-environment jsdom
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => vi.fn());
vi.mock('sonner', () => ({ toast }));

import { stubBackend } from '../../setup/backend.ts';
import Login from '@/pages/login.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import '@/i18n/i18n.ts';

beforeEach(async () => {
  await i18n.changeLanguage('en');
  toast.mockReset();
});
afterEach(cleanup);

describe('Login', () => {
  it('says that the username is held (spec 012, FR-060)', async () => {
    stubBackend({
      getUsersCount: vi.fn().mockResolvedValue({ success: true, data: 2 }),
      signIn: vi.fn().mockRejectedValue(new BackendError('USERNAME_HELD')),
    });
    const view = render(
      <MemoryRouter>
        <Login />
      </MemoryRouter>,
    );
    const input = (name: string) => view.container.querySelector(`input[name="${name}"]`) as HTMLInputElement;
    fireEvent.change(input('username'), { target: { value: 'sara' } });
    fireEvent.change(input('password'), { target: { value: 'secret123' } });
    fireEvent.submit(input('password').closest('form') as HTMLFormElement);

    await waitFor(() => expect(toast).toHaveBeenCalledWith(expect.stringContaining('Someone else uses this username.')));
  });
});
