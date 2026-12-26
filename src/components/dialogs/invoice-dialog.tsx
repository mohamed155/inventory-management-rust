import { useQuery } from '@tanstack/react-query';
import { Printer } from 'lucide-react';
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { ReviewMark } from '@/components/conflicts/review-mark.tsx';
import DecisionEntries from '@/components/dialogs/decision-entries.tsx';
import { useCurrency } from '@/hooks/use-currency.ts';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { InvoiceDocument } from '@/components/invoice/invoice-document.tsx';
import { InvoicePrintRoot } from '@/components/invoice/invoice-print-root.tsx';
import { buildInvoice } from '@/lib/invoice.ts';
import { printInvoice } from '@/lib/print.ts';
import { reportPrintFailure } from '@/lib/error-reporting.ts';
import type { PurchasesListResult } from '@/models/purchases-list-result.ts';
import type { SalesListResult } from '@/models/sales-list-result.ts';
import { getAllPurchaseItems } from '@/services/purchases.ts';
import { getAllSaleItems } from '@/services/sales.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

type InvoiceData =
  | (PurchasesListResult & { type: 'purchase' })
  | (SalesListResult & { type: 'sale' });

type InvoiceDialogProps = {
  open: boolean;
  type: 'purchase' | 'sale';
  data?: InvoiceData;
  close: () => void;
};

function InvoiceDialog({ open, type, data, close }: InvoiceDialogProps) {
  const { t, i18n } = useTranslation();
  const dateFormat = useCurrentSettings((settings) => settings.dateFormat);
  const currency = useCurrency();
  const [printing, setPrinting] = useState(false);
  const openRef = useRef(open);
  useLayoutEffect(() => {
    openRef.current = open;
    return () => {
      openRef.current = false;
    };
  }, [open]);

  const {
    data: items,
    isPending,
    isError,
    refetch,
  } = useQuery({
    queryKey: ['invoice-items', type, data?.id],
    queryFn: () => {
      if (!data) return Promise.resolve([]);
      return type === 'purchase'
        ? getAllPurchaseItems(data.id)
        : getAllSaleItems(data.id);
    },
    enabled: !!data?.id,
  });

  const invoice = useMemo(() => {
    if (!data) return null;
    return buildInvoice(
      data,
      items ?? [],
      { dateFormat, currency, language: i18n.language },
      t,
    );
  }, [currency, data, dateFormat, i18n.language, items, t]);

  const handlePrint = useCallback(() => {
    if (printing || !openRef.current || isPending || isError || !invoice) return;
    setPrinting(true);
    window.requestAnimationFrame(() => {
      if (!openRef.current) {
        setPrinting(false);
        return;
      }
      void printInvoice({
        jobName: invoice.title,
        header: invoice.runningHeader,
        pageLabels: {
          prefix: t('print.pagePrefix'),
          middle: t('print.pageMiddle'),
          suffix: t('print.pageSuffix'),
        },
      })
        .then((result) => {
          if (!result.ok && result.reason === 'failed') {
            toast.error(t('print.failed'));
            reportPrintFailure();
          }
        })
        .finally(() => setPrinting(false));
    });
  }, [invoice, isError, isPending, printing, t]);

  if (!data || !invoice) return null;

  return (
    <>
      {open && <InvoicePrintRoot invoice={invoice} />}
      <Dialog open={open} onOpenChange={close}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{invoice.title}</DialogTitle>
            {/* Here and not in the document, which the print root shares. */}
            <ReviewMark
              records={[{ type: type === 'sale' ? 'Sale' : 'Purchase', id: data.id }]}
              className="self-start"
            />
          </DialogHeader>
          <InvoiceDocument invoice={invoice} />
          {open && <DecisionEntries type={type} recordId={data.id} />}
          {isError && (
            <div role="alert" className="space-y-2">
              <p>{t('invoice.loadFailed')}</p>
              <Button variant="outline" onClick={() => void refetch()}>
                {t('Retry')}
              </Button>
            </div>
          )}
          <DialogFooter>
            <Button
              variant="outline"
              onClick={handlePrint}
              disabled={isPending || isError || printing}
            >
              <Printer className="w-4 h-4 me-2" />
              {t('Print')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

export default InvoiceDialog;
