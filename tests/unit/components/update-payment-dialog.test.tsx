// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import UpdatePaymentDialog from '@/components/dialogs/update-payment-dialog.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  await i18n.changeLanguage('en');
});

const date = new Date('2026-12-20T00:00:00.000Z');
const paymentData = (type: 'sale' | 'purchase', remainingCost: number) => ({
  id: `${type}-1`, type, date: new Date('2026-12-01T00:00:00.000Z'),
  payDueDate: date, paidAmount: 10, totalCost: 10 + remainingCost,
  remainingCost, discount: 0, status: 'partial',
  customerName: 'Customer', providerName: 'Provider',
});

async function setAmount(value: string) {
  const label = screen.getByText('Payment Amount');
  const input = label.parentElement?.querySelector('input');
  if (!input) throw new Error('Expected payment amount input');
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

function getAmountInput() {
  const label = screen.getByText('Payment Amount');
  const input = label.parentElement?.querySelector('input');
  if (!input) throw new Error('Expected payment amount input');
  return input;
}

describe('UpdatePaymentDialog', () => {
  it.each(['sale', 'purchase'] as const)('uses Payment Amount and submits the amount for %s', async (type) => {
    const onClose = vi.fn();
    render(<UpdatePaymentDialog open type={type} data={paymentData(type, 5) as any} onClose={onClose} />);

    expect(screen.getByRole('button', { name: 'Update Payment' }).closest('[data-slot="dialog-footer"]')).not.toBeNull();
    await setAmount('0.01');
    fireEvent.click(screen.getByRole('button', { name: 'Update Payment' }));

    await waitFor(() => expect(onClose).toHaveBeenCalledWith({ amount: 0.01, payDueDate: date }));
  });

  it('rejects zero with the existing translated validation message', async () => {
    render(<UpdatePaymentDialog open type="sale" data={paymentData('sale', 5) as any} onClose={vi.fn()} />);
    await setAmount('0');
    fireEvent.click(screen.getByRole('button', { name: 'Update Payment' }));
    expect(await screen.findByText('Paid can not be zero or less')).toBeTruthy();
  });

  it('rejects an amount above remaining by more than the cent tolerance', async () => {
    render(<UpdatePaymentDialog open type="sale" data={paymentData('sale', 10) as any} onClose={vi.fn()} />);
    await setAmount('10.01');
    fireEvent.click(screen.getByRole('button', { name: 'Update Payment' }));
    expect(await screen.findByText('New paid amount cannot exceed remaining cost')).toBeTruthy();
  });

  it('accepts 0.50 when the stored remaining is just below it', async () => {
    const onClose = vi.fn();
    render(<UpdatePaymentDialog open type="sale" data={paymentData('sale', 0.4999999) as any} onClose={onClose} />);
    await setAmount('0.50');
    fireEvent.click(screen.getByRole('button', { name: 'Update Payment' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledWith({ amount: 0.5, payDueDate: date }));
  });

  it('submits the parsed amount while the field is still focused', async () => {
    const onClose = vi.fn();
    render(<UpdatePaymentDialog open type="sale" data={paymentData('sale', 30) as any} onClose={onClose} />);
    const input = getAmountInput();
    fireEvent.change(input, { target: { value: '10+5' } });
    fireEvent.click(screen.getByRole('button', { name: 'Update Payment' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledWith({ amount: 15, payDueDate: date }));
  });

  it('blocks saving invalid arithmetic and shows the translated number error', async () => {
    const onClose = vi.fn();
    render(<UpdatePaymentDialog open type="sale" data={paymentData('sale', 30) as any} onClose={onClose} />);
    fireEvent.change(getAmountInput(), { target: { value: '10+' } });
    fireEvent.click(screen.getByRole('button', { name: 'Update Payment' }));
    expect(await screen.findByText('Enter a valid number.')).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('keeps the dialog open and shows the translated backend message when saving fails', async () => {
    const onClose = vi.fn().mockRejectedValue(new BackendError('INVALID_PAYMENT_AMOUNT'));
    render(<UpdatePaymentDialog open type="sale" data={paymentData('sale', 30) as any} onClose={onClose} />);
    await setAmount('5');
    fireEvent.click(screen.getByRole('button', { name: 'Update Payment' }));

    expect(await screen.findByText(
      'Enter an amount above 0, no more than the amount remaining, with at most 2 decimal places',
    )).toBeTruthy();
    expect(onClose).toHaveBeenCalledWith({ amount: 5, payDueDate: date });
    expect(screen.getByText('Payment Amount')).toBeTruthy();
  });
});
