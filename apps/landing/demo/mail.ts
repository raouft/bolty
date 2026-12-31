// Invented mail for the demo. Every person, company and address here is made up; `.example` can't receive mail.
export const ME = 'Noor Haddad';
export const ACCOUNTS = [
  { id: 'work', email: 'noor@paperlane.example', name: 'Noor Haddad' },
  { id: 'home', email: 'noor.haddad@post.example', name: 'Home' },
];

export const LABELS = [
  { id: 'clients', account: 'work', name: 'Clients', color: '#808fee' },
  { id: 'print', account: 'work', name: 'Print', color: '#d97e38' },
  { id: 'money', account: 'work', name: 'Money', color: '#3fb171' },
  { id: 'travel', account: 'home', name: 'Travel', color: '#00b3a4' },
  { id: 'house', account: 'home', name: 'House', color: '#c09000' },
];

export interface MailFile { name: string; mime: string; size: number }
export interface Mail { from: string; to?: string[]; cc?: string[]; min: number; text?: string; html?: string; files?: MailFile[]; views?: number }
export interface Conversation {
  id: string; account: 'work' | 'home'; subject: string; mails: Mail[];
  unread?: boolean; starred?: boolean; labels?: string[]; archived?: boolean; snoozed?: number;
}

const D = 1440;
const me = `${ME} <noor@paperlane.example>`;
const meHome = `${ME} <noor.haddad@post.example>`;
const pixel = (src: string) => `<img src="${src}" width="1" height="1" style="display:block">`;

const newsletter = `<div style="background:#ffffff;padding:8px 0 24px"><table role="presentation" width="600" align="center" cellpadding="0" cellspacing="0" style="font-family:Georgia,serif;color:#23262e">
<tr><td style="padding:8px 0 20px;font-size:13px;letter-spacing:.02em;color:#6b7080;font-family:Helvetica,Arial,sans-serif">Slow Type &nbsp;·&nbsp; Letter 48</td></tr>
<tr><td style="font-size:34px;line-height:1.15;padding-bottom:14px">The case for wide margins</td></tr>
<tr><td style="font-size:17px;line-height:1.6;padding-bottom:16px">A page with room around it asks less of you. The eye finds the start of the next line without hunting, and the thumb has somewhere to rest that isn’t the text.</td></tr>
<tr><td style="font-size:17px;line-height:1.6;padding-bottom:16px">This week we measured forty novels from the same shop floor. The ones people finished had, on average, four millimetres more margin than the ones they returned.</td></tr>
<tr><td style="padding:6px 0 22px"><a href="https://slowtype.example/48" style="display:inline-block;background:#23262e;color:#ffffff;text-decoration:none;font-family:Helvetica,Arial,sans-serif;font-size:14px;padding:11px 18px;border-radius:4px">Read the letter</a></td></tr>
<tr><td style="font-size:12px;line-height:1.5;color:#6b7080;font-family:Helvetica,Arial,sans-serif;border-top:1px solid #e3e4ea;padding-top:14px">You get this because you signed up at slowtype.example.</td></tr>
</table>${pixel('https://slowtype.us1.list-manage.com/track/open.php?u=1&id=48')}</div>`;

const pitch = `<div>Hi Noor,</div><div><br></div><div>Noticed Paperlane is growing and wanted to put Crestline Freight on your radar. We help small studios cut shipping costs by up to a third.</div><div><br></div><div>Worth fifteen minutes on Thursday?</div><div><br></div><div>Dominic Pryce</div><div>Crestline Freight</div>${pixel('https://track.hubspot.com/__ptq.gif?k=14')}${pixel('https://mailtrack.io/trace/mail/9.png')}`;

export const CONVERSATIONS: Conversation[] = [
  {
    id: 'cover', account: 'work', subject: 'Cover proofs, round two', unread: true, starred: true, labels: ['clients', 'print'],
    mails: [
      { from: me, to: ['Tomas Eklund <tomas@harborpress.example>'], min: 2 * D + 190, views: 3, text: 'Hi Tomas,\n\nRound one is attached. The blue is a touch heavy on the uncoated stock, so I’d like to see it one step lighter before we commit.\n\nNoor' },
      { from: 'Tomas Eklund <tomas@harborpress.example>', to: [me], cc: ['Wren Adeyemi <wren@paperlane.example>'], min: 26, text: 'Morning Noor,\n\nThe lighter blue came off the press an hour ago and I think you were right. It sits back and lets the title do the work. Both versions are attached so you can compare them side by side.\n\nIf you’re happy, I can hold Thursday’s slot and we’d have finished copies by the 14th. I just need a yes by noon tomorrow.\n\nTomas', files: [{ name: 'cover-proof-2a.pdf', mime: 'application/pdf', size: 4_404_019 }, { name: 'cover-proof-2b.pdf', mime: 'application/pdf', size: 4_613_734 }] },
    ],
  },
  { id: 'lunch', account: 'home', subject: 'Sunday lunch?', unread: true, mails: [{ from: 'Salma Haddad <salma@post.example>', to: [meHome], min: 48, text: 'Your aunt is bringing the good olives and Idris says he’ll drive. One o’clock, and don’t bring dessert, there are already two.\n\nMama' }] },
  { id: 'schedule', account: 'work', subject: 'Press schedule for March', unread: true, labels: ['print'], mails: [{ from: 'Wren Adeyemi <wren@paperlane.example>', to: [me], min: 71, text: 'I moved the poetry run to the second week so it doesn’t collide with Harbor. That leaves the 20th open if we want it for the reprint.\n\nSchedule attached. Shout if the paper order needs to change.', files: [{ name: 'march-press.xlsx', mime: 'application/vnd.ms-excel', size: 38_912 }] }] },
  { id: 'letter48', account: 'home', subject: 'The case for wide margins', mails: [{ from: 'Slow Type <letters@slowtype.example>', to: [meHome], min: 122, text: 'A page with room around it asks less of you. The eye finds the start of the next line without hunting.', html: newsletter }] },
  { id: 'contract', account: 'work', subject: 'Illustration agreement, signed copy', labels: ['clients'], mails: [{ from: 'Beatriz Okonjo <beatriz@okonjo.example>', to: [me], min: 164, text: 'Signed and attached. I’ve kept the second edition clause as we discussed.\n\nFirst sketches will be with you on Monday.\n\nBeatriz', files: [{ name: 'agreement-signed.pdf', mime: 'application/pdf', size: 212_992 }] }] },
  { id: 'freight', account: 'work', subject: 'Cutting your shipping costs', mails: [{ from: 'Dominic Pryce <dominic@crestlinefreight.example>', to: [me], min: 205, text: 'Noticed Paperlane is growing and wanted to put Crestline Freight on your radar.', html: pitch }] },
  { id: 'train', account: 'home', subject: 'Your booking: Saturday, 9:12, window seat', labels: ['travel'], mails: [{ from: 'Northern Line Rail <tickets@northernline.example>', to: [meHome], min: 251, text: 'You’re booked. Platform numbers go up twenty minutes before departure.\n\nSaturday, 9:12\nCoach C, seat 41, window\n\nYour ticket is attached.', files: [{ name: 'ticket.pdf', mime: 'application/pdf', size: 88_064 }] }] },
  { id: 'paper', account: 'work', subject: 'Re: 120gsm samples', labels: ['print'], mails: [
    { from: me, to: ['Ilse Vermeer <ilse@vermeerpaper.example>'], min: D + 400, text: 'Hi Ilse, could you send the 120gsm in natural as well as white? Same quantity.\n\nNoor' },
    { from: 'Ilse Vermeer <ilse@vermeerpaper.example>', to: [me], min: D + 96, text: 'Both are in the post and should reach you Wednesday. The natural takes ink a little warmer, so test the blue on it first.' }] },
  { id: 'invoice', account: 'work', subject: 'Invoice 0217 is paid', labels: ['money'], mails: [{ from: 'Ledgerwell <billing@ledgerwell.example>', to: [me], min: D + 182, text: 'Harbor Press paid invoice 0217. The money will reach your account in two working days.' }] },
  { id: 'boiler', account: 'home', subject: 'Boiler service on the 9th', labels: ['house'], mails: [{ from: 'Pereira & Daughters <office@pereiraheating.example>', to: [meHome], min: D + 260, text: 'We’ll be with you between 8 and 10. Please keep the cupboard under the stairs clear.' }] },
  { id: 'reading', account: 'work', subject: 'Reading copies for the shop', starred: true, labels: ['clients'], mails: [{ from: 'Anselm Fry <anselm@foxandfry.example>', to: [me], min: D + 341, text: 'We sold the last three over the weekend. Could you spare another ten before the launch? Happy to collect.' }] },
  { id: 'photos', account: 'home', subject: 'Photos from the lake', mails: [{ from: 'Idris Haddad <idris@post.example>', to: [meHome], min: 2 * D + 75, text: 'Forty of them, sorry. The one with the dog and the canoe is worth the scroll.', files: [{ name: 'lake.zip', mime: 'application/zip', size: 16_252_928 }] }] },
  { id: 'launch', account: 'work', subject: 'Launch evening, guest list', labels: ['clients'], mails: [{ from: 'Wren Adeyemi <wren@paperlane.example>', to: [me], min: 2 * D + 130, text: 'Sixty-two yes, eleven maybe. The shop holds seventy if we move the table by the door.' }] },
  { id: 'esme', account: 'work', subject: 'Notes on chapter nine', mails: [{ from: 'Esme Quill <esme@quill.example>', to: [me], min: 3 * D + 20, text: 'You’re right about the ending. I cut the last page and it lands harder without it. New file attached.', files: [{ name: 'chapter-nine-v4.docx', mime: 'application/msword', size: 61_440 }] }] },
  { id: 'library', account: 'home', subject: 'Two books due on Friday', mails: [{ from: 'Eastgate Library <notices@eastgatelibrary.example>', to: [meHome], min: 3 * D + 240, text: 'The Living Mountain and A Pattern Language are due back on Friday. Nobody is waiting for either, so you can renew both.' }] },
  { id: 'fair', account: 'work', subject: 'Small press fair: table 14', labels: ['travel'], mails: [{ from: 'Margins Fair <hello@marginsfair.example>', to: [me], min: 4 * D + 60, text: 'You have table 14, near the window. Doors open to exhibitors at 8. Tea is free, the sandwiches are not.' }] },
  { id: 'tax', account: 'work', subject: 'Quarterly figures', labels: ['money'], mails: [{ from: 'Priyanka Rao <priyanka@raoledger.example>', to: [me], min: 5 * D + 15, text: 'All reconciled. One receipt is missing from the 11th, probably the ferry.' }] },
  { id: 'garden', account: 'home', subject: 'Allotment rota', labels: ['house'], mails: [{ from: 'Greenbank Allotments <rota@greenbank.example>', to: [meHome], min: 5 * D + 300, text: 'You’re on watering for the week of the 18th. The key is under the third pot.' }] },
  { id: 'typeface', account: 'work', subject: 'License for the display face', labels: ['money'], mails: [{ from: 'Foundry Nine <orders@foundrynine.example>', to: [me], min: 9 * D, text: 'Your desktop license covers five seats. The files are in your account whenever you need them again.' }] },
  { id: 'reprint', account: 'work', subject: 'Reprint, 1,500 copies', labels: ['print', 'clients'], mails: [{ from: 'Tomas Eklund <tomas@harborpress.example>', to: [me], min: 10 * D, text: 'If you go to 1,500 the unit price drops under four. I’d do it, the first run went in six weeks.' }] },
  { id: 'cabin', account: 'home', subject: 'The cabin is yours from the 3rd', labels: ['travel'], mails: [{ from: 'Hollis Brandt <hollis@brandt.example>', to: [meHome], min: 12 * D, text: 'Key is in the lockbox by the mailbox. No signal up there, which I’m told is the point.' }] },
  // Not in the inbox: found by search and in other views.
  { id: 'oldproof', account: 'work', subject: 'Cover proofs, round one', archived: true, labels: ['print'], mails: [{ from: 'Tomas Eklund <tomas@harborpress.example>', to: [me], min: 16 * D, text: 'First pass attached. The blue is heavier than on screen.', files: [{ name: 'cover-proof-1.pdf', mime: 'application/pdf', size: 4_100_000 }] }] },
  { id: 'quote', account: 'work', subject: 'Quote for the spring list', archived: true, labels: ['print', 'money'], mails: [{ from: 'Tomas Eklund <tomas@harborpress.example>', to: [me], min: 31 * D, text: 'Three titles, 1,000 of each, sewn binding. Quote attached and good for sixty days.', files: [{ name: 'spring-quote.pdf', mime: 'application/pdf', size: 90_112 }] }] },
  { id: 'dentist', account: 'home', subject: 'Checkup reminder', snoozed: 3 * D, mails: [{ from: 'Alder Street Dental <desk@alderdental.example>', to: [meHome], min: 6 * D, text: 'It’s been six months. Reply with a morning that suits you.' }] },
  { id: 'sent1', account: 'work', subject: 'Contract for the ferry book', archived: true, mails: [{ from: me, to: ['Esme Quill <esme@quill.example>'], min: 6 * D + 30, views: 1, text: 'Esme, the contract is attached. No rush, end of the month is fine.\n\nNoor' }] },
];

export const SNIPPETS = [
  { name: 'Proof approved', body: 'Hi {{firstName}},\n\nApproved. Please go ahead and hold the slot.\n\nNoor' },
  { name: 'Submission reply', body: 'Hi {{firstName}},\n\nThank you for sending this. We read everything and answer within six weeks.\n\nNoor' },
  { name: 'Delivery address', body: 'Paperlane, 4 Mill Yard. The bell is on the left.' },
];

/** Suggested endings, keyed by how the sentence starts. */
export const ENDINGS = [
  'The lighter blue is the one. Please hold Thursday’s slot.',
  'Thanks for turning this around so quickly.',
  'Let me know if you need anything else from me.',
  'Looking forward to seeing the finished copies.',
  'Happy to go ahead with the second version.',
  'Sounds good, see you on Sunday.',
  'Could you send that over by Friday?',
  'I’ll take a look this afternoon and get back to you.',
];
