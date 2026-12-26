import { describe, expect, it } from 'vitest';
import { conflictTypeKey } from '../../../src/components/conflicts/type-labels.ts';
import ar from '../../../src/i18n/locales/ar.ts';
import en from '../../../src/i18n/locales/en.ts';

const LOCALES = { en: en as Record<string, unknown>, ar: ar as Record<string, unknown> };
const LANGUAGES = ['en', 'ar'] as const;

/** `ConflictType::as_str` in `src-tauri/src/sync/conflicts.rs`. */
const TYPES = [
  'field',
  'edit_delete',
  'items',
  'count_correction',
  'paid_correction',
  'duplicate_username',
  'duplicate_phone',
  'last_admin',
  'last_inventory',
  'payment_range',
  'add_delete',
  'combined_rule',
  'shortage',
  'resolution',
];

/** Every text of this feature has this prefix, so later texts are checked without editing this file. */
const featureTexts = (locale: Record<string, unknown>) =>
  Object.entries(locale).filter(
    (entry): entry is [string, string] =>
      entry[0].startsWith('conflicts.') && typeof entry[1] === 'string',
  );

/** FR-009, with the inflected forms and the Arabic equivalents. */
const FORBIDDEN = {
  en: [/\bmerg(e|es|ed|ing|er)\b/i, /\bsync(s|ed|ing|hroni[sz]\w*)?[\s-]*logs?\b/i, /\bmovements?\b/i],
  ar: [/دمج|مدمج|مزامن|حرك[ةه]|حركات/],
};

const withoutDiacritics = (text: string) => text.replace(/[\u064B-\u065F\u0670]/g, '');

const PLURAL_SUFFIX = /_(zero|one|two|few|many|other)$/;

/** The plural keys that `language` needs and `texts` lacks. */
function missingPlurals(texts: [string, string][], language: string): string[] {
  const keys = new Set(texts.map(([key]) => key));
  const plural = new Set(
    texts
      .filter(([key, text]) => PLURAL_SUFFIX.test(key) || text.includes('{{count}}'))
      .map(([key]) => key.replace(PLURAL_SUFFIX, '')),
  );
  const { pluralCategories } = new Intl.PluralRules(language).resolvedOptions();
  return [...plural].flatMap((base) =>
    pluralCategories.map((form) => `${base}_${form}`).filter((key) => !keys.has(key)),
  );
}

describe('conflict type labels (FR-006)', () => {
  it.each(TYPES)('%s has its own label in both languages', (type) => {
    const key = conflictTypeKey(type);

    expect(key).not.toBe(conflictTypeKey('from_a_newer_version'));
    for (const language of LANGUAGES) {
      expect(LOCALES[language][key]).toEqual(expect.any(String));
    }
  });

  it('gives every type a different label', () => {
    for (const language of LANGUAGES) {
      const labels = TYPES.map((type) => LOCALES[language][conflictTypeKey(type)]);
      expect(new Set(labels).size).toBe(TYPES.length);
    }
  });

  it.each(['from_a_newer_version', '', 'constructor', 'toString'])(
    'asks for an update for the unknown type "%s"',
    (type) => {
      expect(LOCALES.en[conflictTypeKey(type)]).toBe('Update the app to resolve this');
      expect(LOCALES.ar[conflictTypeKey(type)]).toEqual(expect.any(String));
    },
  );
});

/** The texts of the batch history, which links to decisions, outside the `conflicts.` prefix. */
const BATCH_HISTORY = [
  'Batch History',
  'No history yet',
  'Resulting quantity',
  'Unknown user',
  'Before upgrade',
  'Open sale',
  'Open purchase',
  'View decision',
  'Changed by a conflict decision',
];

describe('conflict texts (FR-004, FR-009)', () => {
  it.each(LANGUAGES)('no %s text of the batch history uses a forbidden word', (language) => {
    const texts = BATCH_HISTORY.map((key) => [key, LOCALES[language][key]] as const);

    expect(texts.filter(([, text]) => typeof text !== 'string')).toEqual([]);
    expect(
      texts.filter(([, text]) =>
        FORBIDDEN[language].some((word) => word.test(withoutDiacritics(String(text)))),
      ),
    ).toEqual([]);
  });

  it.each(LANGUAGES)('has the popup texts in %s (IPC contract)', (language) => {
    for (const key of ['count', 'count_one', 'count_other', 'review', 'later']) {
      expect(LOCALES[language][`conflicts.notice.${key}`]).toEqual(expect.any(String));
    }
  });

  it.each(LANGUAGES)('no %s text uses a forbidden word', (language) => {
    const texts = featureTexts(LOCALES[language]);
    expect(texts.length).toBeGreaterThan(TYPES.length);

    const offending = texts.filter(([, text]) =>
      FORBIDDEN[language].some((word) => word.test(withoutDiacritics(text))),
    );
    expect(offending).toEqual([]);
  });

  it.each(LANGUAGES)('every %s plural has all the forms of the language', (language) => {
    expect(missingPlurals(featureTexts(LOCALES[language]), language)).toEqual([]);
  });

  it('notices a missing plural form', () => {
    const texts: [string, string][] = [['conflicts.count_one', '1'], ['conflicts.count_other', 'n']];

    expect(missingPlurals(texts, 'en')).toEqual([]);
    expect(missingPlurals(texts, 'ar').sort()).toEqual(
      ['few', 'many', 'two', 'zero'].map((form) => `conflicts.count_${form}`),
    );
  });
});
