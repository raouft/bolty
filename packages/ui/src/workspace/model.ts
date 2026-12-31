/** Thread ids are only unique per account, so the UI keys threads by both. */
export type ThreadKey = string & { readonly __threadKey: unique symbol };

export function threadKey(thread: { account_id: string; id: string }): ThreadKey {
  return `${thread.account_id}\u0000${thread.id}` as ThreadKey;
}

export function parseThreadKey(key: ThreadKey): { accountId: string; id: string } {
  const separator = key.indexOf('\u0000');
  return { accountId: key.slice(0, separator), id: key.slice(separator + 1) };
}
