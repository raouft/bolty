// Runs before first paint so the page opens in the saved theme; the real value lives in the core's settings; BoltyApp mirrors it here.
if (localStorage.getItem('bolty.workspaceTheme') !== 'light') document.documentElement.classList.add('dark');
