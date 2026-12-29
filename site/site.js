const root = document.documentElement;
const theme = document.querySelector('.theme');

function setTheme(dark) {
  root.dataset.theme = dark ? 'dark' : 'light';
  theme.setAttribute('aria-checked', String(dark));
  document.querySelector('meta[name="theme-color"]').content = dark ? '#0c1426' : '#ffecd3';
}

setTheme(root.dataset.theme === 'dark');
theme.hidden = false;
theme.addEventListener('click', () => {
  setTheme(root.dataset.theme !== 'dark');
  try {
    localStorage.setItem('lilt-theme', root.dataset.theme);
  } catch { /* Keep the theme for this page when storage is unavailable. */ }
});

const menu = document.querySelector('.menu');
const links = document.querySelector('#links');
function closeMenu() {
  menu.setAttribute('aria-expanded', 'false');
}
menu.addEventListener('click', () => {
  menu.setAttribute('aria-expanded', String(menu.getAttribute('aria-expanded') !== 'true'));
});
document.addEventListener('click', event => {
  if (!menu.contains(event.target)) closeMenu();
});
document.addEventListener('focusin', event => {
  if (!menu.contains(event.target) && !links.contains(event.target)) closeMenu();
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    closeMenu();
    menu.focus();
  }
});

async function copyCommand(code) {
  try {
    await navigator.clipboard.writeText(code.textContent);
    return 'Copied';
  } catch {
    const selection = window.getSelection();
    selection.selectAllChildren(code);
    try {
      if (document.execCommand('copy')) {
        selection.removeAllRanges();
        return 'Copied';
      }
    } catch { /* Leave the command selected for manual copying. */ }
    return 'Selected. Copy manually';
  }
}

const icons = document.querySelector('.copy').children;
document.querySelectorAll('.copy').forEach(button => {
  if (!button.childElementCount) {
    for (const icon of icons) button.append(icon.cloneNode(true));
  }
  const code = button.previousElementSibling;
  const status = button.nextElementSibling;
  let timer;
  button.addEventListener('click', async () => {
    const message = await copyCommand(code);
    clearTimeout(timer);
    status.textContent = message;
    button.classList.toggle('copied', message === 'Copied');
    timer = setTimeout(() => {
      button.classList.remove('copied');
      status.textContent = '';
    }, 2200);
  });
});

document.querySelectorAll('[data-dialog]').forEach(link => {
  const dialog = document.getElementById(link.dataset.dialog);
  link.addEventListener('click', event => {
    event.preventDefault();
    dialog.showModal();
  });
  dialog.querySelector('.dialog-close').addEventListener('click', () => dialog.close());
  dialog.addEventListener('click', event => {
    if (event.target !== dialog) return;
    const { left, right, top, bottom } = dialog.getBoundingClientRect();
    if (event.clientX < left || event.clientX > right ||
        event.clientY < top || event.clientY > bottom) dialog.close();
  });
});

const privacy = document.getElementById('privacy-dialog');
privacy.addEventListener('close', () => {
  if (location.hash === '#privacy') history.replaceState(null, '', location.pathname + location.search);
});
if (location.hash === '#privacy') privacy.showModal();
