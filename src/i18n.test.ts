import { describe, expect, it } from 'vitest';
import { TABLES } from './i18n';

const keys = (l: 'en' | 'ru' | 'uk') => Object.keys(TABLES[l]).sort();
const vars = (s: string) => (s.match(/\{[a-zA-Z]+\}/g) ?? []).sort().join(',');

describe('translations', () => {
  it('have the same keys in every language', () => {
    expect(keys('ru')).toEqual(keys('en'));
    expect(keys('uk')).toEqual(keys('en'));
  });

  it('keep the same placeholders and have no empty strings', () => {
    for (const k of keys('en') as (keyof (typeof TABLES)['en'])[]) {
      for (const l of ['en', 'ru', 'uk'] as const) {
        expect(TABLES[l][k].length, `${l}:${k}`).toBeGreaterThan(0);
        expect(vars(TABLES[l][k]), `${l}:${k}`).toBe(vars(TABLES.en[k]));
      }
    }
  });
});
