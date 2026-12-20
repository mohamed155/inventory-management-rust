import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge.tsx';
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table.tsx';
import type { Invoice } from '@/lib/invoice.ts';

export function InvoiceDocument({ invoice }: { invoice: Invoice }) {
  const { t } = useTranslation();

  return (
    <div className="invoice-document space-y-4 text-start">
      <div className="invoice-info grid grid-cols-2 gap-4">
        <div>
          <h6>{invoice.counterpartLabel}</h6>
          <p><bdi className="invoice-text">{invoice.counterpartName}</bdi></p>
        </div>
        <div>
          <h6>{t('Date')}</h6>
          <p>{invoice.date}</p>
        </div>
        <div>
          <h6>{t('Payment Due')}</h6>
          <p>{invoice.payDueDate}</p>
        </div>
        <div>
          <h6>{t('Status')}</h6>
          <Badge>{invoice.statusLabel}</Badge>
        </div>
        <div>
          <h6>{t('Created By')}</h6>
          <p><bdi className="invoice-text">{invoice.createdBy}</bdi></p>
        </div>
      </div>

      <section>
        <h6>{t('Products')}</h6>
        <Table className="invoice-lines">
          <TableHeader>
            <TableRow>
              <TableHead>{t('Product')}</TableHead>
              <TableHead>{t('Quantity')}</TableHead>
              <TableHead>{t('Unit Price')}</TableHead>
              <TableHead>{t('Total')}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {invoice.lines.map((line) => (
              <TableRow key={line.key}>
                <TableCell><bdi className="invoice-text">{line.name}</bdi></TableCell>
                <TableCell>{line.quantity}</TableCell>
                <TableCell>{line.unitPrice}</TableCell>
                <TableCell>{line.lineTotal}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </section>

      <div className="invoice-totals">
        <div className="flex items-center justify-between">
          <h6>{t('Total Amount:')}</h6>
          <p>{invoice.total}</p>
        </div>
        {invoice.discount !== null && (
          <>
            <div className="flex items-center justify-between">
              <h6>{t('Discount')}</h6>
              <p>{invoice.discount}</p>
            </div>
            <div className="flex items-center justify-between">
              <h6>{t('Total After Discount')}</h6>
              <p>{invoice.totalAfterDiscount}</p>
            </div>
          </>
        )}
        <div className="flex items-center justify-between">
          <h6>{t('Paid Amount:')}</h6>
          <p className="text-green-600">{invoice.paid}</p>
        </div>
        <div className="flex items-center justify-between">
          <h6>{t('Remaining Amount:')}</h6>
          <p className="text-red-600">{invoice.remaining}</p>
        </div>
      </div>
    </div>
  );
}
