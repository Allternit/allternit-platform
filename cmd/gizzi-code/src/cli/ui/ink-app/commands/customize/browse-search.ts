import browse from './browse.json';
import { SECTIONS, type CatalogSection, type CatalogItem } from './catalog';

export type Row = { kind: 'shelf'; title: string } | { kind: 'item'; item: CatalogItem };

const shortcuts = Object.entries(browse).flatMap(([group, entries]) =>
  Object.entries(entries).map(([label, term]) => ({ group, label, term })));

export function catalogRows(section: CatalogSection, filter: typeof shortcuts[number] | null): Row[] {
  return (filter ? SECTIONS : [section]).flatMap(group =>
    group.shelves.flatMap(s => {
      const matches = s.items.filter(item => !filter ||
        `${item.name} ${item.description} ${item.category ?? ''}`.toLowerCase().includes(filter.term));
      return matches.length ? [{ kind: 'shelf' as const, title: filter ? `${group.title} · ${s.title}` : s.title },
        ...matches.map(item => ({ kind: 'item' as const, item }))] : [];
    }));
}

// The offline directory is smaller than the online Catalog. Only offer
// shortcuts that lead to at least one item in this snapshot.
export const categories = shortcuts.flatMap(shortcut => {
  const count = catalogRows(SECTIONS[0]!, shortcut).filter(row => row.kind === 'item').length;
  return count ? [{ ...shortcut, count }] : [];
});
export const groups = [...new Set(categories.map(c => c.group))];
