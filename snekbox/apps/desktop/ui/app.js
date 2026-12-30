(() => {
  const snekbox = window.SnekBox;
  let cmdEntries = [];

  function syncVipUi(vipActive, vipMode = 'none') {
    const vipPill = document.querySelector('#nav-deploy-vip');
    if (vipPill) vipPill.hidden = Boolean(vipActive);
    const badge = document.querySelector('#vip-status-badge');
    if (badge) {
      badge.textContent = vipActive ? (vipMode === 'online' ? 'VIP Online' : 'VIP') : 'Chưa kích hoạt';
      badge.className = `status ${vipActive ? 'status--running' : 'status--stopped'}`;
    }
    const gate = document.querySelector('#deploy-vip-gate');
    const workspace = document.querySelector('#deploy-workspace');
    if (gate) gate.hidden = Boolean(vipActive);
    if (workspace) workspace.hidden = !vipActive;
    const actions = document.querySelector('#deploy-header-actions');
    if (actions) {
      actions.querySelectorAll('button').forEach(btn => { btn.disabled = !vipActive; });
    }
  }

  function updateOverview(data) {
    const services = data.services || [];
    const runnable = services.filter(s => s.type === 'service');
    const running = runnable.filter(s => s.state === 'running');
    const alerts = (data.health?.results || []).filter(r => !r.ok).length;
    document.querySelector('#nav-running-count').textContent = String(running.length);
    document.querySelector('#nav-sites-count').textContent = String((data.sites || []).length);
    const alertPill = document.querySelector('#nav-alerts-count');
    if (alertPill) {
      alertPill.hidden = !alerts;
      alertPill.textContent = String(alerts);
    }
    const phpId = data.settings.phpRuntime;
    const phpName = services.find(service => service.id === phpId)?.name || phpId || 'PHP';
    const envLabel = document.querySelector('#env-chip-text');
    envLabel.textContent = `${snekbox.phpRuntimeLabel(phpName)} · .${data.settings.tld}`;
    envLabel.title = `${phpName} · .${data.settings.tld}`;
    const dot = document.querySelector('#topbar-dot');
    dot.classList.toggle('pulse-dot--idle', !running.length);
    document.querySelector('#topbar-status').textContent = running.length
      ? `Hệ thống đang chạy · ${running.map(s => s.name).join(' · ')}`
      : 'Hệ thống đang chờ · Chưa có dịch vụ nào chạy';
    const topAlerts = document.querySelector('#topbar-alerts');
    topAlerts.hidden = !alerts;
    if (alerts) document.querySelector('#topbar-alerts-text').textContent = `${alerts} cảnh báo`;
    const mailpit = runnable.find(s => s.id === 'mailpit');
    const mailpitBadge = document.querySelector('#tool-mailpit-status');
    if (mailpitBadge) {
      mailpitBadge.className = `status ${mailpit?.state === 'running' ? 'status--running' : 'status--installed'}`;
      mailpitBadge.textContent = mailpit?.state === 'running' ? 'Đang chạy :8025' : 'Web :8025';
    }
  }

  function renderTools(data) {
    const sel = document.querySelector('#terminal-site');
    const openBtn = document.querySelector('#open-terminal');
    if (!sel || !data) return;
    const sites = data.sites || [];
    if (!sites.length) {
      const opt = snekbox.makeEl('option', 'field__option', '-- Chưa có dự án --');
      opt.value = '';
      opt.disabled = true;
      opt.selected = true;
      sel.replaceChildren(opt);
      if (openBtn) openBtn.disabled = true;
      return;
    }
    const prev = sel.value;
    sel.replaceChildren(...sites.map(s => Object.assign(snekbox.makeEl('option', 'field__option', `${s.name} (${s.php})`), { value: s.name })));
    if (sites.some(s => s.name === prev)) sel.value = prev;
    if (openBtn) openBtn.disabled = false;
  }

  function renderPinnedNav() {
    const pinned = snekbox.state.current?.settings?.pinnedNav || [];
    const group = document.querySelector('#nav-pinned-group');
    const list = document.querySelector('#nav-pinned-list');
    if (!group || !list) return;
    group.hidden = !pinned.length;
    list.replaceChildren(...pinned.map(viewId => {
      const src = document.querySelector(`.navigation__item[data-view="${viewId}"]`);
      if (!src) return null;
      const clone = src.cloneNode(true);
      clone.addEventListener('click', () => showView(viewId));
      return clone;
    }).filter(Boolean));
  }

  let lastViewTimer;
  let lastViewSaving = false;
  let pendingLastView = '';
  const benchmarkEnabled = window.__SNEKBOX_BENCHMARK__ === true;
  let navigationVersion = 0;

  async function saveLastView() {
    if (lastViewSaving || !pendingLastView) return;
    const view = pendingLastView;
    pendingLastView = '';
    lastViewSaving = true;
    const result = await window.api.saveLastView(view).catch(() => null);
    lastViewSaving = false;
    if (result?.ok) {
      if (snekbox.state.current?.settings) snekbox.state.current.settings.lastView = view;
      if (pendingLastView === view) pendingLastView = '';
    } else if (!pendingLastView) {
      snekbox.toast(result?.error || 'Không thể lưu màn hình cuối.', 'warning');
    }
    if (pendingLastView) saveLastView();
  }

  function showView(name, startup = false) {
    const target = document.querySelector(`#view-${name}`) ? name : 'dashboard';
    const previous = snekbox.state.activeView;
    const version = ++navigationVersion;
    const started = benchmarkEnabled && !startup ? performance.now() : 0;
    let viewReady;
    if (snekbox.state.activeView === 'settings' && target !== 'settings') snekbox.modules.settings?.cancelThemePreview();
    document.body.removeAttribute('data-mobile-nav');
    document.querySelector('#mobile-nav-toggle')?.setAttribute('aria-expanded', 'false');
    snekbox.state.activeView = target;
    document.querySelectorAll('.tab-view').forEach(panel => {
      const match = panel.id === `view-${target}`;
      panel.hidden = !match;
      panel.classList.toggle('tab-view--active', match);
    });
    document.querySelectorAll('.navigation__item[data-view]').forEach(item => {
      const active = item.dataset.view === target;
      item.classList.toggle('navigation__item--current', active);
      if (active) item.setAttribute('aria-current', 'page');
      else item.removeAttribute('aria-current');
    });

    if (target === 'dashboard') {
      viewReady = snekbox.modules.dashboard?.refresh(false);
      snekbox.modules.dashboard?.startPolling();
      window.dispatchEvent(new CustomEvent('devtool-dashboard-show'));
    } else {
      snekbox.modules.dashboard?.stopPolling();
    }
    if (previous !== target) window.dispatchEvent(new Event('snekbox-view-change'));
    if (target === 'services') viewReady = snekbox.modules.services?.onShow();
    if (target === 'sites') viewReady = snekbox.modules.projects?.render();
    if (target === 'databases') viewReady = snekbox.modules.database?.loadDatabases();
    if (target === 'backup') viewReady = snekbox.modules.backup?.loadBackups();
    if (target === 'nasani') viewReady = snekbox.modules.nasani?.populateSites();
    if (target === 'multilang') viewReady = snekbox.modules.multilang?.initView();
    if (target === 'deploy') viewReady = snekbox.modules.deploy?.initView();
    if (target === 'terminal') viewReady = snekbox.modules.terminal?.populateSites();
    if (target === 'git') viewReady = snekbox.modules.git?.refresh();
    if (target === 'settings') viewReady = snekbox.modules.settings?.fillSettings();
    const logsReady = snekbox.modules.logs?.syncPolling();
    if (target === 'logs') viewReady = logsReady;

    if (target !== 'project-detail' && snekbox.state.current?.settings &&
        snekbox.state.current.workspace?.writable !== false &&
        (pendingLastView || lastViewSaving || snekbox.state.current.settings.lastView !== target)) {
      pendingLastView = target;
      clearTimeout(lastViewTimer);
      lastViewTimer = setTimeout(saveLastView, 200);
    }
    if (benchmarkEnabled && (startup || previous !== target) && snekbox.isWindowVisible()) {
      Promise.resolve(viewReady).then(() => {
        requestAnimationFrame(() => requestAnimationFrame(() => {
          if (version === navigationVersion && snekbox.isWindowVisible()) {
            window.api.benchmarkViewReady(performance.now() - started, startup);
          }
        }));
      }).catch(() => {});
    }
  }

  function renderAll(data) {
    if (!data) return;
    snekbox.state.current = data;
    syncVipUi(Boolean(data.vipActive), data.vipMode || 'none');
    snekbox.modules.settings?.syncTheme(data.settings.theme || 'dark');
    snekbox.applyTheme(snekbox.modules.settings?.previewTheme() || data.settings.theme || 'dark');
    snekbox.applyCompact(Boolean(data.settings.compactMode));
    snekbox.applySidebarCollapsed(Boolean(data.settings.sidebarCollapsed));
    updateOverview(data);
    renderPinnedNav();
    snekbox.modules.services?.render(data);
    snekbox.modules.logs?.populateServices(data);
    if (snekbox.state.activeView === 'sites') snekbox.modules.projects?.render(data);
    snekbox.modules.settings?.renderHealth(data.health);
    renderTools(data);
    if (snekbox.state.activeView === 'dashboard') {
      snekbox.modules.dashboard?.renderServiceStrip(data);
      snekbox.modules.dashboard?.renderRecentProjects(data);
    }
    const regErr = document.querySelector('#registry-errors');
    if (regErr) regErr.textContent = (data.registryErrors || []).map(e => `${e.file}: ${e.error}`).join('\n');
  }

  function buildCommands(databases = snekbox.state.databases) {
    const items = [
      { label: 'Mở Dashboard', hint: 'Tổng quan', action: () => showView('dashboard') },
      { label: 'Mở Dịch vụ', hint: 'Services', action: () => showView('services') },
      { label: 'Mở Dự án', hint: 'Projects', action: () => showView('sites') },
      { label: 'Tạo nhanh dự án', hint: 'Wizard 4 bước', action: () => snekbox.modules.scaffold?.open() },
      { label: 'Mở Cơ sở dữ liệu', hint: 'Database', action: () => showView('databases') },
      { label: 'Mở Terminal tích hợp', hint: 'Ctrl + `', action: () => showView('terminal') },
      { label: 'Mở Git Manager', hint: 'Git', action: () => showView('git') },
      { label: 'Mở Backup Center', hint: 'ZIP Backup', action: () => showView('backup') },
      { label: 'Mở NASANI Tools', hint: 'Validator', action: () => showView('nasani') },
      { label: 'Mở Đa ngôn ngữ', hint: 'Multilang', action: () => showView('multilang') },
      { label: 'Mở Nhật ký', hint: 'Logs', action: () => showView('logs') },
      { label: 'Mở Cài đặt', hint: 'Settings', action: () => showView('settings') },
      { label: 'Chạy tất cả dịch vụ', hint: 'Service', action: () => snekbox.mutate(() => window.api.startAll(), 'Đã chạy tất cả dịch vụ.') },
      { label: 'Dừng tất cả dịch vụ', hint: 'Service', action: () => snekbox.mutate(() => window.api.stopAll(), 'Đã dừng tất cả dịch vụ.') }
    ];
    if (snekbox.state.current?.vipActive) {
      items.push({ label: 'Mở Deploy Hosting', hint: 'VIP', action: () => showView('deploy') });
    }
    for (const service of snekbox.state.current?.services || []) {
      if (!['service', 'runtime'].includes(service.type)) continue;
      const port = window.devtoolDashboard?.portOf?.(service, snekbox.state.current.settings);
      items.push({ label: service.name, hint: port ? 'localhost:' + port : service.type, action: () => {
        showView('dashboard');
        requestAnimationFrame(() => window.dispatchEvent(new CustomEvent('devtool-select', { detail: service.id })));
      } });
    }
    for (const site of (snekbox.state.current?.sites || [])) {
      items.push({
        label: `Dự án: ${site.host}`,
        hint: site.type.toUpperCase(),
        name: site.name,
        action: () => snekbox.modules.projectDetail?.open(site.name)
      });
    }
    for (const db of databases) {
      items.push({
        label: `Database: ${db}`,
        hint: 'Lọc danh sách',
        name: db,
        action: () => snekbox.modules.database?.openFor(db)
      });
    }
    return items;
  }

  function renderCommandList(query = '') {
    const listEl = document.querySelector('#command-list');
    const emptyEl = document.querySelector('#command-empty');
    if (!listEl) return;
    const q = snekbox.searchText(query).trim().replace(/\s+/g, ' ');
    const terms = q ? q.split(' ') : [];
    const matches = cmdEntries.map(item => {
      const label = snekbox.searchText(item.label);
      const name = snekbox.searchText(item.name);
      const searchable = `${label} ${name} ${snekbox.searchText(item.hint)}`;
      if (!terms.every(term => searchable.includes(term))) return null;
      let score = 0;
      if (q && (name === q || label === q)) score = 2;
      else if (q && (name.startsWith(q) || label.startsWith(q))) score = 1;
      return { item, score };
    }).filter(Boolean).sort((a, b) => b.score - a.score);
    emptyEl.hidden = Boolean(matches.length);
    listEl.replaceChildren(...matches.slice(0, 20).map(({ item }) => {
      const btn = snekbox.makeEl('button', 'command-item');
      btn.type = 'button';
      btn.append(snekbox.makeEl('span', 'command-item__title', item.label), snekbox.makeEl('span', 'command-item__hint', item.hint));
      btn.addEventListener('click', () => {
        document.querySelector('#dialog-command').close();
        item.action();
      });
      return btn;
    }));
  }

  async function openCommandPalette() {
    const dialog = document.querySelector('#dialog-command');
    const input = document.querySelector('#command-input');
    if (dialog.open) {
      input.focus();
      return;
    }
    const entries = buildCommands();
    cmdEntries = entries;
    input.value = '';
    renderCommandList('');
    dialog.showModal();
    input.focus();

    const res = await window.api.databases().catch(() => null);
    if (!dialog.open || cmdEntries !== entries) return;
    cmdEntries = buildCommands(res?.ok && Array.isArray(res.data) ? res.data : []);
    if (document.activeElement === input) renderCommandList(input.value);
  }

  function bindGlobalUi() {
    document.querySelector('#mobile-nav-toggle')?.addEventListener('click', () => {
      const open = document.body.getAttribute('data-mobile-nav') !== 'open';
      document.body.setAttribute('data-mobile-nav', open ? 'open' : 'closed');
      document.querySelector('#mobile-nav-toggle').setAttribute('aria-expanded', String(open));
    });
    document.querySelectorAll('.navigation__item[data-view]').forEach(btn => {
      btn.addEventListener('click', () => showView(btn.dataset.view));
    });
    document.querySelector('#sidebar-collapse-btn')?.addEventListener('click', async () => {
      const next = document.body.getAttribute('data-sidebar') !== 'collapsed';
      snekbox.applySidebarCollapsed(next);
      window.api.setSettings({ sidebarCollapsed: next }).catch(() => {});
    });
    document.querySelector('#theme-toggle-btn')?.addEventListener('click', () => {
      const cur = document.documentElement.getAttribute('data-theme') || 'dark';
      const next = cur === 'dark' ? 'light' : 'dark';
      snekbox.applyTheme(next);
      if (snekbox.state.current?.settings) snekbox.state.current.settings.theme = next;
      snekbox.modules.settings?.syncTheme(next, true);
      window.api.setSettings({ theme: next }).catch(() => {});
    });
    document.querySelector('#dialog-command').addEventListener('keydown', event => {
      if (event.isComposing || event.keyCode === 229) return;
      const options = [...document.querySelectorAll('#command-list .command-item')];
      if (!options.length) return;
      const index = options.indexOf(document.activeElement);
      if (event.key === 'Enter' && event.target.id === 'command-input') {
        event.preventDefault();
        options[0].click();
      } else if (['ArrowDown', 'ArrowUp'].includes(event.key)) {
        event.preventDefault();
        const next = event.key === 'ArrowDown' ? index + 1 : index < 0 ? options.length - 1 : index - 1;
        options[(next + options.length) % options.length].focus();
      }
    });
    document.querySelector('#open-command')?.addEventListener('click', openCommandPalette);
    document.querySelector('#command-input')?.addEventListener('input', e => renderCommandList(e.target.value));
    document.querySelector('#topbar-alerts')?.addEventListener('click', () => {
      showView('settings');
      snekbox.modules.settings?.openTab('health');
    });
    document.querySelector('#open-localhost')?.addEventListener('click', () => {
      const port = snekbox.state.current?.settings?.apachePort || 80;
      snekbox.request(() => window.api.openUrl(`http://localhost:${port}/`));
    });
    document.querySelector('#open-root')?.addEventListener('click', () => snekbox.request(() => window.api.openPath('root')));
    document.querySelector('#quit-app')?.addEventListener('click', () => window.api.quit());
    document.querySelector('#open-mailpit')?.addEventListener('click', () => snekbox.request(() => window.api.openUrl('http://127.0.0.1:8025/')));
    document.querySelector('#open-phpmyadmin')?.addEventListener('click', () => {
      const port = snekbox.state.current?.settings?.apachePort || 80;
      snekbox.request(() => window.api.openUrl(`http://localhost:${port}/phpmyadmin/`));
    });
    document.querySelector('#open-terminal')?.addEventListener('click', () => {
      const site = document.querySelector('#terminal-site')?.value;
      if (site) snekbox.request(() => window.api.openTerminal(site), `Đã mở terminal cho ${site}.`);
    });
    document.querySelectorAll('[data-open-config]').forEach(btn => {
      btn.addEventListener('click', () => snekbox.request(() => window.api.openConfig(btn.dataset.openConfig)));
    });
    document.addEventListener('keydown', event => {
      if (event.key === 'Escape' && document.body.getAttribute('data-mobile-nav') === 'open') {
        document.body.removeAttribute('data-mobile-nav');
        document.querySelector('#mobile-nav-toggle')?.setAttribute('aria-expanded', 'false');
        document.querySelector('#mobile-nav-toggle')?.focus();
      }
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        openCommandPalette();
      } else if ((event.ctrlKey || event.metaKey) && event.key === '`') {
        event.preventDefault();
        showView('terminal');
      }
    });
  }

  snekbox.showView = showView;
  snekbox.renderAll = renderAll;

  async function bootstrap() {
    bindGlobalUi();
    Object.values(snekbox.modules).forEach(mod => {
      if (typeof mod?.init === 'function') mod.init();
    });
    let visibilityVersion = 0;
    function updateWindowVisibility(visible) {
      snekbox.windowVisible = visible;
      window.dispatchEvent(new Event('snekbox-window-visibility'));
    }
    window.api.onWindowVisibility?.(visible => {
      visibilityVersion++;
      updateWindowVisibility(visible);
    });
    window.api.windowVisible?.().then(res => {
      if (!visibilityVersion) updateWindowVisibility(res?.ok ? res.data : true);
    }).catch(() => {
      if (!visibilityVersion) updateWindowVisibility(true);
    });
    window.api.onStatus?.(renderAll);
    window.api.onNotice?.(msg => {
      snekbox.showNotice(msg, true);
      snekbox.toast(msg, 'warning');
    });
    window.api.onProgress?.(p => {
      const bar = document.querySelector('#progress-bar');
      const lbl = document.querySelector('#progress-label');
      if (bar && p.total) bar.value = Math.round((p.bytes / p.total) * 100);
      if (lbl && p.stage) lbl.textContent = p.stage === 'extract' ? 'Đang giải nén…' : p.stage === 'done' ? 'Hoàn tất.' : 'Đang tải về…';
    });

    const retryBootstrap = async () => {
      const fresh = await window.api.state().catch(err => ({ ok: false, error: err?.message || 'Không thể kết nối backend Tauri.' }));
      if (fresh?.ok) {
        renderAll(fresh.data);
        showView(fresh.data.settings?.lastView || 'dashboard');
      } else {
        showView('dashboard');
        snekbox.modules.dashboard?.renderError(fresh?.error || 'Không thể kết nối backend Tauri.', retryBootstrap);
      }
    };

    const initial = await window.api.state().catch(err => ({ ok: false, error: err?.message || 'Không thể kết nối backend Tauri.' }));
    if (initial?.ok) {
      renderAll(initial.data);
      const startView = initial.data.settings?.lastView || 'dashboard';
      showView(startView, true);
    } else {
      showView('dashboard');
      snekbox.modules.dashboard?.renderError(initial?.error || 'Không thể kết nối backend Tauri.', retryBootstrap);
    }
  }

  bootstrap();
})();
