import { core } from '../core';

/** Brand logos keyed by sender domain. Rows render initials until a logo arrives. */
class LogoStore {
  urls = $state<Record<string, string>>({});
  private requested = new Set<string>();

  url(address: string): string | null {
    const email = address.toLowerCase();
    const domain = email.slice(email.lastIndexOf('@') + 1);
    if (!email.includes('@') || !domain) return null;
    const url = this.urls[domain];
    if (url) return url;
    if (!this.requested.has(domain)) {
      this.requested.add(domain);
      void core.senderLogo(email).then((svg) => {
        if (svg) this.urls[domain] = URL.createObjectURL(new Blob([svg as Uint8Array<ArrayBuffer>], { type: 'image/svg+xml' }));
      });
    }
    return null;
  }
}

export const logos = new LogoStore();
