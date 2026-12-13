import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

// jsdom cannot lay out a printed page, so these guard the rules that keep long invoices paginating.
const css = readFileSync('src/styles/print.css', 'utf8');
const printBlock = css.slice(css.indexOf('@media print'));

describe('print.css', () => {
  it('overrides the dialog scroll lock, which is more specific than html/body', () => {
    expect(printBlock).toMatch(/body\[data-scroll-locked\][^{]*\{[^}]*overflow:\s*visible\s*!important/);
    expect(printBlock).toMatch(/body\[data-scroll-locked\][^{]*\{[^}]*position:\s*static\s*!important/);
  });

  it('lets the products table container break across pages', () => {
    expect(printBlock).toMatch(/\[data-slot="table-container"\][^{]*\{[^}]*overflow:\s*visible\s*!important/);
  });

  it('repeats the table header and keeps rows and totals whole', () => {
    expect(printBlock).toMatch(/thead\s*\{[^}]*display:\s*table-header-group/);
    expect(printBlock).toMatch(/\.invoice-lines tr,\s*\.invoice-totals\s*\{[^}]*break-inside:\s*avoid/);
  });
});
