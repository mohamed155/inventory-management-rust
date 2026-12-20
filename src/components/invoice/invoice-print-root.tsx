import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { InvoiceDocument } from '@/components/invoice/invoice-document.tsx';
import type { Invoice } from '@/lib/invoice.ts';
import { cssString } from '@/lib/invoice.ts';

export function InvoicePrintRoot({ invoice }: { invoice: Invoice }) {
  const { t, i18n } = useTranslation();
  const [container, setContainer] = useState<HTMLDivElement | null>(null);

  useEffect(() => {
    const root = document.createElement('div');
    root.id = 'invoice-print-root';
    root.dir = invoice.dir;
    root.lang = i18n.language;
    document.body.append(root);

    const style = document.createElement('style');
    style.dataset.invoicePage = '';
    style.textContent = `@page { @bottom-center { content: ${cssString(t('print.pagePrefix'))} counter(page) ${cssString(t('print.pageMiddle'))} counter(pages) ${cssString(t('print.pageSuffix'))}; } @top-center { content: ${cssString(invoice.runningHeader)}; } } @page :first { @top-center { content: none; } }`;
    document.head.append(style);
    setContainer(root);

    return () => {
      root.remove();
      style.remove();
      setContainer(null);
    };
  }, [invoice.dir, invoice.runningHeader, i18n.language, t]);

  if (!container) return null;

  return createPortal(
    <>
      <h1 className="invoice-title">{invoice.title}</h1>
      <InvoiceDocument invoice={invoice} />
    </>,
    container,
  );
}
