/** `Conflict.type` values this app version knows, with the translation key of each label. */
const TYPE_KEYS: Record<string, string> = {
  field: 'conflicts.type.field',
  edit_delete: 'conflicts.type.edit_delete',
  items: 'conflicts.type.items',
  count_correction: 'conflicts.type.count_correction',
  paid_correction: 'conflicts.type.paid_correction',
  duplicate_username: 'conflicts.type.duplicate_username',
  duplicate_phone: 'conflicts.type.duplicate_phone',
  last_admin: 'conflicts.type.last_admin',
  last_inventory: 'conflicts.type.last_inventory',
  payment_range: 'conflicts.type.payment_range',
  add_delete: 'conflicts.type.add_delete',
  combined_rule: 'conflicts.type.combined_rule',
  shortage: 'conflicts.type.shortage',
  resolution: 'conflicts.type.resolution',
};

/** Every type this app version knows, for a filter. */
export const CONFLICT_TYPES = Object.keys(TYPE_KEYS);

/** The translation key of a conflict type's label. An unknown type asks for an update (FR-006). */
export function conflictTypeKey(type: string): string {
  return Object.hasOwn(TYPE_KEYS, type) ? TYPE_KEYS[type] : 'conflicts.type.unknown';
}

/**
 * The title of a record. No change names the built-in inventory until somebody renames it, so its empty
 * title stands for the name every database starts with, which the rest of the app shows.
 */
export function recordTitle(recordType: string, recordId: string, title: string): string {
  return !title && recordType === 'Inventory' && recordId === 'default' ? 'المخزن الرئيسي' : title;
}
