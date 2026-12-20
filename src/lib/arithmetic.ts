export type ArithmeticResult =
  | { valid: true; value: number }
  | { valid: false };

const normalize = (input: string): string => {
  let normalized = '';
  for (const character of input) {
    const code = character.codePointAt(0) ?? 0;
    if (code >= 0x0660 && code <= 0x0669) {
      normalized += String(code - 0x0660);
    } else if (code >= 0x06f0 && code <= 0x06f9) {
      normalized += String(code - 0x06f0);
    } else if (character === '٫') {
      normalized += '.';
    } else if (character === '×') {
      normalized += '*';
    } else if (character === '÷') {
      normalized += '/';
    } else if (character === '−') {
      normalized += '-';
    } else {
      normalized += character;
    }
  }
  return normalized;
};

class Parser {
  private position = 0;
  private readonly input: string;

  constructor(input: string) {
    this.input = input;
  }

  parse(): number {
    const value = this.expression();
    this.skipSpaces();
    if (this.position !== this.input.length || !Number.isFinite(value)) {
      throw new Error('Invalid arithmetic expression');
    }
    return value;
  }

  private expression(): number {
    let value = this.term();
    while (true) {
      this.skipSpaces();
      const operator = this.input[this.position];
      if (operator !== '+' && operator !== '-') return value;
      this.position += 1;
      const right = this.term();
      value = operator === '+' ? value + right : value - right;
    }
  }

  private term(): number {
    let value = this.unary();
    while (true) {
      this.skipSpaces();
      const operator = this.input[this.position];
      if (operator !== '*' && operator !== '/') return value;
      this.position += 1;
      const right = this.unary();
      if (operator === '/' && right === 0) {
        throw new Error('Division by zero');
      }
      value = operator === '*' ? value * right : value / right;
    }
  }

  private unary(): number {
    this.skipSpaces();
    const operator = this.input[this.position];
    if (operator === '+' || operator === '-') {
      this.position += 1;
      const value = this.unary();
      return operator === '-' ? -value : value;
    }
    return this.primary();
  }

  private primary(): number {
    this.skipSpaces();
    if (this.input[this.position] === '(') {
      this.position += 1;
      const value = this.expression();
      this.skipSpaces();
      if (this.input[this.position] !== ')') {
        throw new Error('Unclosed parenthesis');
      }
      this.position += 1;
      return value;
    }

    const rest = this.input.slice(this.position);
    const match = /^(?:\d+(?:\.\d*)?|\.\d+)/.exec(rest);
    if (!match) throw new Error('Expected a number');
    this.position += match[0].length;
    return Number(match[0]);
  }

  private skipSpaces(): void {
    while (/\s/.test(this.input[this.position] ?? '')) this.position += 1;
  }
}

export function parseArithmetic(input: string): ArithmeticResult {
  const normalized = normalize(input);
  if (normalized.trim() === '') return { valid: true, value: 0 };
  if (!/^[\d\s+\-*/().]+$/.test(normalized)) return { valid: false };
  try {
    return { valid: true, value: new Parser(normalized).parse() };
  } catch {
    return { valid: false };
  }
}
