export interface WorkspaceToast {
  message: string;
  undoable: boolean;
  action?: { label: string; run: () => void };
}

let toastTimer: ReturnType<typeof setTimeout> | null = null;

export class ToastState {
  current = $state<WorkspaceToast | null>(null);

  show(toast: WorkspaceToast, durationMs = 2200) {
    if (toastTimer) {
      clearTimeout(toastTimer);
    }

    this.current = toast;
    toastTimer = setTimeout(() => {
      this.current = null;
      toastTimer = null;
    }, durationMs);
  }

  dismiss() {
    if (toastTimer) {
      clearTimeout(toastTimer);
      toastTimer = null;
    }

    this.current = null;
  }
}

let singleton: ToastState | null = null;

export function getToastState(): ToastState {
  return (singleton ??= new ToastState());
}
