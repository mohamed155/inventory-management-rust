import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import ar from '../../../src/i18n/locales/ar.ts';
import en from '../../../src/i18n/locales/en.ts';

const SRC = join(import.meta.dirname, '..', '..', '..', 'src');
const LOCALES = join(SRC, 'i18n', 'locales');

function sourceFiles(directory: string): string[] {
  return readdirSync(directory).flatMap((name) => {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) {
      return path === LOCALES ? [] : sourceFiles(path);
    }
    return /\.(ts|tsx)$/.test(name) && !name.endsWith('.d.ts') ? [path] : [];
  });
}

/** The string literals a translation call can resolve to: `t('a')` and `t(flag ? 'a' : 'b')`. */
function literalKeys(argument: ts.Expression): string[] {
  if (ts.isStringLiteral(argument) || ts.isNoSubstitutionTemplateLiteral(argument)) {
    return [argument.text];
  }
  if (ts.isConditionalExpression(argument)) {
    return [...literalKeys(argument.whenTrue), ...literalKeys(argument.whenFalse)];
  }
  if (ts.isParenthesizedExpression(argument)) return literalKeys(argument.expression);
  return [];
}

function isTranslationCall(call: ts.CallExpression): boolean {
  const callee = call.expression;
  if (ts.isIdentifier(callee)) return callee.text === 't';
  return ts.isPropertyAccessExpression(callee) && callee.name.text === 't';
}

/** Every literal key passed to a translation call, with where it is used. */
function collectLiteralKeys(): Map<string, string[]> {
  const found = new Map<string, string[]>();
  for (const file of sourceFiles(SRC)) {
    const text = readFileSync(file, 'utf8');
    const kind = file.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
    const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, kind);
    const visit = (node: ts.Node) => {
      if (ts.isCallExpression(node) && isTranslationCall(node) && node.arguments.length > 0) {
        const { line } = source.getLineAndCharacterOfPosition(node.getStart(source));
        const where = `${relative(SRC, file)}:${line + 1}`;
        for (const key of literalKeys(node.arguments[0])) {
          found.set(key, [...(found.get(key) ?? []), where]);
        }
      }
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
  return found;
}

describe('literal translation keys (Constitution VII, FR-008)', () => {
  const keys = collectLiteralKeys();
  const locales = { en: en as Record<string, unknown>, ar: ar as Record<string, unknown> };

  it('finds the translation calls it is meant to check', () => {
    // Guards against a scanner that silently finds nothing.
    expect(keys.size).toBeGreaterThan(200);
    expect(keys.has('backup.title')).toBe(true);
    expect(keys.has('Cancel')).toBe(true);
  });

  it('every literal key used with t() exists in both the English and the Arabic locale', () => {
    const missing = [...keys.entries()]
      .flatMap(([key, uses]) =>
        (['en', 'ar'] as const)
          .filter((locale) => typeof locales[locale][key] !== 'string')
          .map((locale) => `${locale}: "${key}" (${uses[0]})`),
      );
    expect(missing).toEqual([]);
  });

  it('the loading label has an Arabic translation, not the English text', () => {
    expect(locales.en['Loading...']).toBe('Loading...');
    expect(locales.ar['Loading...']).toBe('جارٍ التحميل...');
  });
});
