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
      if (event.key === 'ArrowLeft') {
        const back = menuEl.querySelector('.ctx-menu__item--back');
        if (back) {
          event.preventDefault();
          back.click();
        }
        return;
      }
      if (event.key === 'ArrowRight' && document.activeElement?.getAttribute('aria-haspopup') === 'menu') {
        event.preventDefault();
        document.activeElement.click();
        return;
      }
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

    openAt(x, y, items = [], source = null) {
      const menu = ensureMenu();
      anchorEl = source || document.activeElement;
      anchorRect = anchorEl?.getBoundingClientRect();
      let position = null;
      const render = (entries, parent = null, focusLabel = '') => {
        menu.setAttribute('aria-label', parent?.label || 'Thao tác');
        menu.replaceChildren(...(parent ? [{ label: '← Quay lại', back: true, action: () => render(parent.entries, parent.parent, parent.label) }, { separator: true }, ...entries] : entries).map(item => {
          if (item.separator) {
            const sep = document.createElement('div');
            sep.className = 'ctx-menu__sep';
            sep.setAttribute('role', 'separator');
            return sep;
          }
          const btn = document.createElement('button');
          btn.type = 'button';
          btn.className = 'ctx-menu__item' + (item.danger ? ' ctx-menu__item--danger' : '');
          if (item.back) btn.classList.add('ctx-menu__item--back');
          btn.setAttribute('role', 'menuitem');
          if (item.children) btn.setAttribute('aria-haspopup', 'menu');
          btn.disabled = Boolean(item.disabled);
          const label = document.createElement('span');
          label.className = 'ctx-menu__label';
          label.textContent = item.label;
          btn.append(label);
          if (item.hint || item.children) {
            const hint = document.createElement('span');
            hint.className = 'ctx-menu__hint';
            hint.textContent = item.children ? '›' : item.hint;
            btn.append(hint);
          }
          btn.addEventListener('click', event => {
            event.stopPropagation();
            if (item.children) {
              render(item.children, { entries, parent, label: item.label });
              return;
            }
            if (item.back) {
              item.action();
              return;
            }
            menu.hidden = true;
            item.action?.();
          });
          return btn;
        }));
        menu.hidden = false;
        menu.scrollTop = 0;
        const edge = parseFloat(getComputedStyle(menu).getPropertyValue('--menu-edge')) || 20;
        const vw = document.documentElement.clientWidth;
        const vh = document.documentElement.clientHeight;
        const width = menu.offsetWidth;
        const height = menu.offsetHeight;
        const preferredLeft = position?.left ?? (source ? anchorRect.right - width : x);
        const preferredTop = position?.top ?? (source && anchorRect.bottom + 8 + height > vh - edge ? anchorRect.top - height - 8 : y);
        const left = Math.max(edge, Math.min(preferredLeft, vw - width - edge));
        const top = Math.max(edge, Math.min(preferredTop, vh - height - edge));
        position = { left, top };
        menu.style.left = `${left}px`;
        menu.style.top = `${top}px`;
        const buttons = [...menu.querySelectorAll('.ctx-menu__item:not(:disabled)')];
        const focusTarget = buttons.find(button => button.querySelector('.ctx-menu__label')?.textContent === focusLabel) || buttons[0];
        focusTarget?.focus({ preventScroll: true });
      };
      render(items);
    },

    openForButton(anchorBtn, items = []) {
      const rect = anchorBtn.getBoundingClientRect();
      this.openAt(rect.left, rect.bottom + 8, items, anchorBtn);
    }
  };
})();
