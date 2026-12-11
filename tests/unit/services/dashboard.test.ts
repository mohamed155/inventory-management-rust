import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { BackendError, type BackendErrorCode } from '@/lib/backend-errors.ts';

const ok = <T>(data: T) => ({ success: true as const, data });

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('dashboard service', () => {
  it('getTotalSalesAmount delegates to backend', async () => {
    const mock = stubBackend({
      getTotalSalesAmount: vi.fn().mockResolvedValue(ok(1500)),
    });
    const { getTotalSalesAmount } = await import(
      '../../../src/services/dashboard.ts'
    );
    const result = await getTotalSalesAmount();
    expect(mock.getTotalSalesAmount).toHaveBeenCalledOnce();
    expect(result).toBe(1500);
  });

  it('getTotalPurchasesAmount delegates to backend', async () => {
    const mock = stubBackend({
      getTotalPurchasesAmount: vi.fn().mockResolvedValue(ok(800)),
    });
    const { getTotalPurchasesAmount } = await import(
      '../../../src/services/dashboard.ts'
    );
    const result = await getTotalPurchasesAmount();
    expect(mock.getTotalPurchasesAmount).toHaveBeenCalledOnce();
    expect(result).toBe(800);
  });

  it('getTotalProfit delegates to backend', async () => {
    const mock = stubBackend({
      getTotalProfit: vi.fn().mockResolvedValue(ok(700)),
    });
    const { getTotalProfit } = await import(
      '../../../src/services/dashboard.ts'
    );
    const result = await getTotalProfit();
    expect(mock.getTotalProfit).toHaveBeenCalledOnce();
    expect(result).toBe(700);
  });

  it('getDueFromCustomers delegates to backend', async () => {
    const mock = stubBackend({
      getDueFromCustomers: vi.fn().mockResolvedValue(ok(200)),
    });
    const { getDueFromCustomers } = await import(
      '../../../src/services/dashboard.ts'
    );
    const result = await getDueFromCustomers();
    expect(mock.getDueFromCustomers).toHaveBeenCalledOnce();
    expect(result).toBe(200);
  });

  it('getDueToProviders delegates to backend', async () => {
    const mock = stubBackend({
      getDueToProviders: vi.fn().mockResolvedValue(ok(300)),
    });
    const { getDueToProviders } = await import(
      '../../../src/services/dashboard.ts'
    );
    const result = await getDueToProviders();
    expect(mock.getDueToProviders).toHaveBeenCalledOnce();
    expect(result).toBe(300);
  });

  it('getAllOverduePayments delegates to backend', async () => {
    const mock = stubBackend();
    const { getAllOverduePayments } = await import(
      '../../../src/services/dashboard.ts'
    );
    await getAllOverduePayments();
    expect(mock.getAllOverduePayments).toHaveBeenCalledOnce();
  });

  it('getExpiringProducts passes days through and hydrates expirationDate', async () => {
    const mock = stubBackend({
      getExpiringProducts: vi.fn().mockResolvedValue(ok([{
        name: 'Tea', expirationDate: '2026-12-11T00:00:00.000Z', quantity: 2,
      }])),
    });
    const { getExpiringProducts } = await import(
      '../../../src/services/dashboard.ts'
    );
    const [product] = await getExpiringProducts(30);
    expect(mock.getExpiringProducts).toHaveBeenCalledWith('', 30);
    expect(product.expirationDate).toBeInstanceOf(Date);
  });

  it('getExpiredProducts delegates to the backend and hydrates expirationDate', async () => {
    const mock = stubBackend({
      getExpiredProducts: vi.fn().mockResolvedValue(ok([{
        name: 'Tea', expirationDate: '2026-12-09T00:00:00.000Z', quantity: 2,
        daysSinceExpiry: 1,
      }])),
    });
    const service = await import('../../../src/services/dashboard.ts');
    const getExpiredProducts = (service as unknown as {
      getExpiredProducts: () => Promise<Array<{
        name: string;
        expirationDate: Date | string;
        quantity: number;
        daysSinceExpiry: number;
      }>>;
    }).getExpiredProducts;
    const [product] = await getExpiredProducts();

    expect(mock.getExpiredProducts).toHaveBeenCalledWith('');
    expect(product.expirationDate).toBeInstanceOf(Date);
    expect(product.daysSinceExpiry).toBe(1);
  });

  it('preserves a translated invalid dashboard setting backend error', async () => {
    const code = 'INVALID_DASHBOARD_SETTING' as BackendErrorCode;
    const error = new BackendError(code, 'days');
    const mock = stubBackend({
      getExpiringProducts: vi.fn().mockRejectedValue(error),
    });
    const { getExpiringProducts } = await import(
      '../../../src/services/dashboard.ts'
    );

    await expect(getExpiringProducts(-1)).rejects.toMatchObject({
      name: 'BackendError',
      code,
      detail: 'days',
      message: 'Expiry warning and low stock threshold must be whole numbers of 0 or more',
    });
    expect(mock.getExpiringProducts).toHaveBeenCalledWith('', -1);
  });

  it('getLowStockProducts passes threshold argument through unchanged', async () => {
    const mock = stubBackend();
    const { getLowStockProducts } = await import(
      '../../../src/services/dashboard.ts'
    );
    await getLowStockProducts(5.75);
    expect(mock.getLowStockProducts).toHaveBeenCalledWith('', 5.75);
  });

  it('getTopUpcomingPayingCustomers hydrates payDueDate and preserves null phone and overdue', async () => {
    const mock = stubBackend({
      getTopUpcomingPayingCustomers: vi.fn().mockResolvedValue(ok([{
        name: 'Ada Lovelace', phone: null, payDueDate: '2026-12-10T00:00:00.000Z',
        amountDue: 5, overdue: false,
      }])),
    });
    const { getTopUpcomingPayingCustomers } = await import(
      '../../../src/services/dashboard.ts'
    );
    const [customerResult] = await getTopUpcomingPayingCustomers();
    const customer = customerResult as typeof customerResult & { overdue: boolean };
    expect(mock.getTopUpcomingPayingCustomers).toHaveBeenCalledOnce();
    expect(customer.payDueDate).toBeInstanceOf(Date);
    expect(customer.phone).toBeNull();
    expect(customer.overdue).toBe(false);
  });

  it('getTopUpcomingPayingProviders hydrates payDueDate and preserves null phone and overdue', async () => {
    const mock = stubBackend({
      getTopUpcomingPayingProviders: vi.fn().mockResolvedValue(ok([{
        name: 'Provider', phone: null, payDueDate: '2026-12-10T00:00:00.000Z',
        amountDue: 7, overdue: true,
      }])),
    });
    const { getTopUpcomingPayingProviders } = await import(
      '../../../src/services/dashboard.ts'
    );
    const [providerResult] = await getTopUpcomingPayingProviders();
    const provider = providerResult as typeof providerResult & { overdue: boolean };
    expect(mock.getTopUpcomingPayingProviders).toHaveBeenCalledOnce();
    expect(provider.payDueDate).toBeInstanceOf(Date);
    expect(provider.phone).toBeNull();
    expect(provider.overdue).toBe(true);
  });
});
