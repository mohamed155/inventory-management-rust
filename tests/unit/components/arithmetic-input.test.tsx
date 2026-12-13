// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ArithmeticInput } from '@/components/ui/arithmetic-input.tsx';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('ArithmeticInput', () => {
  it('reports parsed values on every keystroke', () => {
    const onChange = vi.fn();
    render(<ArithmeticInput aria-label="amount" value={0} onChange={onChange} />);
    fireEvent.change(screen.getByRole('textbox', { name: 'amount' }), { target: { value: '12*5' } });
    expect(onChange).toHaveBeenLastCalledWith(60);
  });

  it('reports NaN for invalid text and keeps the text visible', () => {
    const onChange = vi.fn();
    render(<ArithmeticInput aria-label="amount" value={0} onChange={onChange} />);
    const input = screen.getByRole('textbox', { name: 'amount' });
    fireEvent.change(input, { target: { value: '12*' } });
    expect(onChange).toHaveBeenLastCalledWith(Number.NaN);
    expect((input as HTMLInputElement).value).toBe('12*');
  });

  it('does not overwrite an unfinished expression when the controlled value changes', () => {
    const onChange = vi.fn();
    const { rerender } = render(<ArithmeticInput aria-label="amount" value={0} onChange={onChange} />);
    const input = screen.getByRole('textbox', { name: 'amount' });
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '12*' } });
    rerender(<ArithmeticInput aria-label="amount" value={12} onChange={onChange} />);
    expect((input as HTMLInputElement).value).toBe('12*');
  });

  it('shows the evaluated result on blur', () => {
    const onChange = vi.fn();
    render(<ArithmeticInput aria-label="amount" value={0} onChange={onChange} />);
    const input = screen.getByRole('textbox', { name: 'amount' });
    fireEvent.change(input, { target: { value: '10+5' } });
    fireEvent.blur(input);
    expect((input as HTMLInputElement).value).toBe('15');
  });

  it('inserts operator keys at the caret without blurring on coarse pointers', () => {
    vi.stubGlobal('matchMedia', vi.fn().mockReturnValue({
      matches: true,
      media: '(pointer: coarse)',
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));
    const onChange = vi.fn();
    render(<ArithmeticInput aria-label="amount" value={0} onChange={onChange} />);
    const input = screen.getByRole('textbox', { name: 'amount' }) as HTMLInputElement;
    fireEvent.change(input, { target: { value: '12' } });
    input.focus();
    input.setSelectionRange(1, 1);
    fireEvent.mouseDown(screen.getByRole('button', { name: 'number.operators.multiply' }));
    fireEvent.click(screen.getByRole('button', { name: 'number.operators.multiply' }));
    expect(input.value).toBe('1×2');
    expect(onChange).toHaveBeenLastCalledWith(2);
    expect(document.activeElement).toBe(input);
  });
});
