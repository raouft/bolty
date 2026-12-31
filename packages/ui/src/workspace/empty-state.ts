import type { ViewId } from '../core';

export interface EmptyStateCopy {
  title: string;
  body: string;
}

const VIEW_COPY: Record<ViewId, [title: string, body: string]> = {
  inbox: ['You’re all caught up', 'New mail will show up here.'],
  starred: ['No starred mail', 'Star a conversation to keep it here.'],
  snoozed: ['Nothing snoozed', 'Snoozed conversations wait here until they’re due.'],
  sent: ['Nothing sent yet', 'Mail you send shows up here.'],
  drafts: ['No drafts', 'Unsent messages are saved here.'],
  all: ['No mail yet', 'Everything in your account shows up here.'],
  spam: ['No spam', 'Nothing has been caught by the spam filter.'],
  trash: ['Trash is empty', 'Deleted conversations stay here for 30 days.'],
};

/** What an empty list says: a search explains itself before the view does. */
export function emptyStateCopy(view: ViewId, search: string): EmptyStateCopy {
  const query = search.trim();
  if (query) {
    return { title: `No results for “${query}”`, body: 'Try different words or check the spelling.' };
  }
  const [title, body] = VIEW_COPY[view];
  return { title, body };
}
