// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { ConfirmProvider, useConfirm } from '@/context/confirm-context.tsx';
import '@/i18n/i18n.ts';

beforeEach(async () => {
  await i18n.changeLanguage('en');
});
afterEach(cleanup);

let confirm: Confirm;

type Confirm = ReturnType<typeof useConfirm>['confirm'];

function Asker({ give }: { give: (confirm: Confirm) => void }) {
  give(useConfirm().confirm);
  return null;
}

/** Asks both questions before either is answered, and records each answer as it arrives. */
async function askTwo() {
  render(
    <ConfirmProvider>
      <Asker give={(given) => { confirm = given; }} />
    </ConfirmProvider>,
  );
  const answers: [string, boolean][] = [];
  await act(async () => {
    void confirm({ title: 'First', message: 'First question' }).then((a) => answers.push(['first', a]));
    void confirm({ title: 'Second', message: 'Second question' }).then((a) => answers.push(['second', a]));
  });
  return answers;
}

const click = (name: string) =>
  act(async () => {
    fireEvent.click(screen.getByRole('button', { name }));
  });

describe('confirm queue (FR-003)', () => {
  it('shows two questions one after the other and gives each its own answer', async () => {
    const answers = await askTwo();

    expect(screen.getByText('First question')).toBeTruthy();
    expect(screen.queryByText('Second question')).toBeNull();

    await click('Confirm');

    expect(answers).toEqual([['first', true]]);
    expect(screen.queryByText('First question')).toBeNull();
    expect(screen.getByText('Second question')).toBeTruthy();

    await click('Cancel');

    expect(answers).toEqual([['first', true], ['second', false]]);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('closing the first with Escape refuses only that one', async () => {
    const answers = await askTwo();

    await act(async () => {
      fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    });

    expect(answers).toEqual([['first', false]]);
    expect(screen.getByText('Second question')).toBeTruthy();
  });

  it('does not leave the focus on the button that would also answer the next question', async () => {
    await askTwo();
    screen.getByRole('button', { name: 'Confirm' }).focus();

    await click('Confirm');
    // Radix moves focus from a timer after the old dialog is gone.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 10));
    });

    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Cancel' }));
  });

  it('shows a question asked after the queue emptied', async () => {
    await askTwo();
    await click('Cancel');
    await click('Cancel');

    await act(async () => {
      void confirm('Third question');
    });

    expect(screen.getByText('Third question')).toBeTruthy();
  });
});
