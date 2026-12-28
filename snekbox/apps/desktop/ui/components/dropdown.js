(() => {
  const snekbox = window.SnekBox;
  let menuEl = null;
  let anchorEl = null;
  let anchorRect = null;

  function ensureMenu() {
    if (menuEl) return menuEl;
    menuEl = document.createElement('div');
    menuEl.className = 'ctx-menu';
    menuEl.setAttribute('role', 'menu');
    menuEl.hidden = true;
    document.body.append(menuEl);
    document.addEventListener('click', event => {
      if (menuEl && !menuEl.hidden && !menuEl.contains(event.target) && !anchorEl?.contains(event.target)) {
        menuEl.hidden = true;
      }
    });
    document.addEventListener('keydown', event => {
      if (event.key === 'Escape' && menuEl && !menuEl.hidden) {
        menuEl.hidden = true;
        anchorEl?.focus();
      }
    });
    menuEl.addEventListener('keydown', event => {
      if (!['ArrowDown', 'ArrowUp', 'Home', 'End', 'Tab'].includes(event.key)) return;
      if (event.key === 'Tab') {
        menuEl.hidden = true;
        anchorEl?.focus();
        return;
      }
      event.preventDefault();
      const items = [...menuEl.querySelectorAll('.ctx-menu__item:not(:disabled)')];
      if (!items.length) return;
      const index = items.indexOf(document.activeElement);
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 : (index + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length;
      items[next].focus();
    });
    window.addEventListener('resize', () => { if (menuEl) menuEl.hidden = true; });
    window.addEventListener('scroll', event => {
      if (!menuEl || menuEl.hidden || menuEl.contains(event.target)) return;
      const currentRect = anchorEl?.getBoundingClientRect();
      if (!anchorRect || !currentRect || currentRect.top !== anchorRect.top || currentRect.left !== anchorRect.left) menuEl.hidden = true;
    }, true);
    return menuEl;
  }

  snekbox.dropdown = {
    close() {
      if (menuEl) menuEl.hidden = true;
    },

    openAt(x, y, items = []) {
      const menu = ensureMenu();
      anchorEl = document.activeElement;
      anchorRect = anchorEl?.getBoundingClientRect();
      menu.replaceChildren(...items.map(item => {
        if (item.separator) {
          const sep = document.createElement('div');
          sep.className = 'ctx-menu__sep';
          sep.setAttribute('role', 'separator');
          return sep;
        }
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'ctx-menu__item' + (item.danger ? ' ctx-menu__item--danger' : '');
        btn.setAttribute('role', 'menuitem');
        btn.disabled = Boolean(item.disabled);
        const label = document.createElement('span');
        label.className = 'ctx-menu__label';
        label.textContent = item.label;
        btn.append(label);
        if (item.hint) {
          const hint = document.createElement('span');
          hint.className = 'ctx-menu__hint';
          hint.textContent = item.hint;
          btn.append(hint);
        }
        btn.addEventListener('click', event => {
          event.stopPropagation();
          menu.hidden = true;
          item.action?.();
        });
        return btn;
      }));
      menu.hidden = false;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const rect = menu.getBoundingClientRect();
      const left = Math.max(8, Math.min(x, vw - rect.width - 8));
      const top = Math.max(8, Math.min(y, vh - rect.height - 8));
      menu.style.left = `${left}px`;
      menu.style.top = `${top}px`;
      menu.querySelector('.ctx-menu__item:not(:disabled)')?.focus({ preventScroll: true });
    },

    openForButton(anchorBtn, items = []) {
      const rect = anchorBtn.getBoundingClientRect();
      this.openAt(rect.left, rect.bottom + 6, items);
      anchorEl = anchorBtn;
      anchorRect = anchorBtn.getBoundingClientRect();
    }
  };
})();
