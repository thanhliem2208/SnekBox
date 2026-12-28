(() => {
  const snekbox = window.SnekBox;
  let rowsSignature = '';
  let runtimeMetrics = {};
  let selectedInstall = '';
  let activeTab = 'overview';
  let extCache = { phpId: '', extensions: [] };

  function serviceMeta(service, settings) {
    if (service.id === 'apache') return { mark: 'AP', kindClass: 'server', cardClass: 'server', port: `:${settings.apachePort} / :${settings.apacheSslPort}` };
    if (service.id === 'mariadb') return { mark: 'DB', kindClass: 'database', cardClass: 'database', port: `:${settings.mysqlPort}` };
    if (service.id === 'mysql') return { mark: 'MY', kindClass: 'database', cardClass: 'database', port: `:${settings.mysqlPort}` };
    if (service.id === 'mailpit') return { mark: 'MP', kindClass: 'server', cardClass: 'mail', port: ':1025 / :8025' };
    if (service.id === 'redis') return { mark: 'RD', kindClass: 'database', cardClass: 'database', port: ':6379' };
    if (service.id === 'nginx') return { mark: 'NG', kindClass: 'server', cardClass: 'server', port: ':8088' };
    return { mark: service.id.slice(0, 2).toUpperCase(), kindClass: 'runtime', cardClass: 'mail', port: '—' };
  }

  function switchSvcTab(tab) {
    activeTab = ['overview', 'php-ext', 'ports'].includes(tab) ? tab : 'overview';
    document.querySelectorAll('[data-svc-tab]').forEach(btn => {
      const active = btn.dataset.svcTab === activeTab;
      btn.classList.toggle('sub-tab--active', active);
      btn.setAttribute('aria-selected', String(active));
    });
    ['overview', 'php-ext', 'ports'].forEach(key => {
      const pane = document.querySelector(`#svc-pane-${key}`);
      if (pane) pane.hidden = key !== activeTab;
    });
    if (activeTab === 'php-ext') loadPhpExtensions();
    if (activeTab === 'ports') scanPorts();
  }

  function openInstall(service) {
    selectedInstall = service.id;
    const dialog = document.querySelector('#install-dialog');
    document.querySelector('#install-title').textContent = `Cài ${service.name}`;
    const urlInput = document.querySelector('#download-url');
    urlInput.value = service.downloadUrl || '';
    document.querySelector('#install-local').hidden = service.format === 'phar' || service.format === 'file';
    document.querySelector('#install-description').textContent = service.format === 'phar' || service.format === 'file'
      ? 'Tải trực tiếp từ đường dẫn HTTPS bên dưới.'
      : 'Chọn file ZIP Windows x64 hoặc tải qua link HTTPS.';
    dialog.showModal();
  }

  async function runInstall(url, id = selectedInstall) {
    const progress = document.querySelector('#install-progress');
    progress.hidden = false;
    document.querySelector('#progress-label').textContent = `Đang cài ${id}…`;
    const res = await snekbox.mutate(() => window.api.install(id, url), `Đã cài ${id}.`);
    progress.hidden = true;
    if (res?.warning) snekbox.showNotice(res.warning, true);
  }

  function renderQuickAdd(services) {
    const quickAdd = document.querySelector('#quick-add');
    const select = document.querySelector('#quick-add-service');
    if (!quickAdd || !select) return;
    const missing = services.filter(s => !s.installed);
    quickAdd.hidden = !missing.length;
    const prev = select.value;
    select.replaceChildren(...missing.map(svc => {
      const opt = snekbox.makeEl('option', 'field__option', svc.name);
      opt.value = svc.id;
      return opt;
    }));
    if (missing.some(m => m.id === prev)) select.value = prev;
  }

  function renderPhpRuntimeSelect(services) {
    const select = document.querySelector('#php-ext-runtime');
    if (!select) return;
    const prev = select.value;
    const installed = services.filter(s => s.kind === 'php' && s.installed);
    select.replaceChildren(...installed.map(s => {
      const opt = snekbox.makeEl('option', 'field__option', s.name);
      opt.value = s.id;
      return opt;
    }));
    if (installed.some(s => s.id === prev)) select.value = prev;
    else if (installed.length) select.value = snekbox.state.current?.settings?.phpRuntime || installed[0].id;
  }

  async function refreshRuntimeMetrics() {
    const res = await window.api.telemetryServices().catch(() => null);
    if (res?.ok && res.data) {
      runtimeMetrics = res.data;
      rowsSignature = '';
      render(snekbox.state.current);
    }
  }

  async function scanPorts() {
    const list = document.querySelector('#ports-conflict-list');
    const badge = document.querySelector('#svc-ports-count');
    if (!list) return;
    const res = await snekbox.invokeData(() => window.api.telemetryPorts());
    if (!res) return;
    if (badge) {
      badge.textContent = String(res.length);
      badge.hidden = !res.length;
    }
    if (!res.length) {
      const li = snekbox.makeEl('li', 'dash-empty');
      li.append(snekbox.makeEl('span', 'dash-empty__text', 'Tất cả cổng đều trống'));
      list.replaceChildren(li);
      return;
    }
    list.replaceChildren(...res.map(item => {
      const li = snekbox.makeEl('li', 'activity-item');
      const body = snekbox.makeEl('div', 'activity-item__body');
      body.append(
        snekbox.makeEl('strong', 'activity-item__title', `:${item.port}`),
        snekbox.makeEl('span', 'activity-item__meta', `PID ${item.pid}${item.processName ? ' · ' + item.processName : ''}`)
      );
      li.append(body, snekbox.makeEl('span', 'tag-badge tag-badge--accent', 'Đang dùng'));
      return li;
    }));
  }

  function renderPhpExtGrid() {
    const grid = document.querySelector('#php-ext-grid');
    if (!grid) return;
    const q = (document.querySelector('#php-ext-search')?.value || '').trim().toLowerCase();
    const list = extCache.extensions.filter(ext => !q || ext.name.toLowerCase().includes(q));
    if (!list.length) {
      const empty = snekbox.makeEl('div', 'dash-empty');
      empty.append(snekbox.makeEl('span', 'dash-empty__text', extCache.phpId ? 'Không tìm thấy extension' : 'Chưa cài PHP runtime'));
      grid.replaceChildren(empty);
      return;
    }
    grid.replaceChildren(...list.map(ext => {
      const label = snekbox.makeEl('label', 'ext-item');
      const input = document.createElement('input');
      input.type = 'checkbox';
      input.className = 'check-item__input';
      input.checked = Boolean(ext.enabled);
      input.disabled = !ext.installed && !ext.enabled;
      input.addEventListener('change', async () => {
        const updated = await snekbox.invokeData(() => window.api.phpExtensionsSet(extCache.phpId, ext.name, input.checked));
        if (updated) {
          ext.enabled = input.checked;
          snekbox.toast(`${input.checked ? 'Đã bật' : 'Đã tắt'} ${ext.name}.`, 'success');
        } else {
          input.checked = !input.checked;
        }
      });
      label.append(input, snekbox.makeEl('span', 'check-item__label', ext.name));
      return label;
    }));
  }

  async function loadPhpExtensions() {
    const select = document.querySelector('#php-ext-runtime');
    if (!select || !select.value) {
      extCache = { phpId: '', extensions: [] };
      renderPhpExtGrid();
      return;
    }
    const res = await snekbox.invokeData(() => window.api.phpExtensionsList(select.value));
    if (!res) return;
    extCache = { phpId: res.phpId, extensions: res.extensions || [] };
    renderPhpExtGrid();
  }

  async function openConfigEditor(key) {
    const data = await snekbox.invokeData(() => window.api.configRead(key));
    if (!data) return;
    snekbox.modal.openConfigEditor({
      key,
      title: `Sửa ${key}`,
      content: data.content,
      onSave: async content => {
        const saved = await snekbox.invokeData(() => window.api.configWrite(key, content));
        if (!saved) return false;
        snekbox.toast(`Đã lưu ${key}.`, 'success');
        return true;
      }
    });
  }

  function statusLabel(service) {
    if (!service.installed) return 'Chưa cài';
    if (service.state === 'running') return 'Chạy';
    if (service.state === 'stopped') return 'Tắt';
    if (service.state === 'error') return 'Lỗi';
    return snekbox.state.labels[service.state] || service.state;
  }

  function render(data) {
    if (!data) return;
    const list = document.querySelector('#service-list');
    if (!list) return;
    const services = data.services || [];
    const runnable = services.filter(s => s.type === 'service');
    const running = runnable.filter(s => s.state === 'running');
    document.querySelector('#services-summary').textContent = `${running.length}/${runnable.length} chạy`;
    document.querySelector('#startup-notice').textContent = data.startupNotice || '';
    document.querySelector('#startup-notice').hidden = !data.startupNotice;
    document.querySelector('#services-empty').hidden = Boolean(services.length);

    const sig = JSON.stringify([services, data.busy, snekbox.state.pending, data.settings.apachePort, data.settings.apacheSslPort, data.settings.mysqlPort, data.settings.databaseServer, data.settings.httpsAllSites, runtimeMetrics]);
    if (sig === rowsSignature) return;
    rowsSignature = sig;

    renderQuickAdd(services);
    renderPhpRuntimeSelect(services);

    const disabled = data.busy || snekbox.state.pending;
    list.replaceChildren(...runnable.map(service => {
      const meta = serviceMeta(service, data.settings);
      const isRunning = service.state === 'running';
      const isError = service.state === 'error';
      const rt = runtimeMetrics[service.id] || {};
      const card = snekbox.makeEl('article', `service-card service-card--${meta.cardClass}${isRunning ? ' service-card--running' : ''}${!service.installed ? ' service-card--muted' : ''}`);

      const head = snekbox.makeEl('div', 'service-card__head');
      const mark = snekbox.makeEl('span', `item-name__mark item-name__mark--${meta.kindClass}`, meta.mark);
      mark.setAttribute('aria-hidden', 'true');
      const info = snekbox.makeEl('div', 'service-card__info');
      info.append(
        snekbox.makeEl('strong', 'service-card__name', service.name),
        snekbox.makeEl('span', 'service-card__port', meta.port)
      );
      const statusEl = snekbox.makeEl('span', `status${isRunning ? ' status--running' : isError ? ' status--error' : service.installed ? ' status--installed' : ''}`, statusLabel(service));
      head.append(mark, info, statusEl);
      card.append(head);

      if (isRunning && rt.pid) {
        const rtRow = snekbox.makeEl('div', 'service-runtime-row', `PID ${rt.pid} · ${snekbox.formatBytes(rt.ramBytes)} · ${snekbox.formatUptime(rt.uptimeSec)}`);
        card.append(rtRow);
      } else if (rt.crashCount > 0) {
        const rtRow = snekbox.makeEl('div', 'service-runtime-row service-runtime-row--warn', `Crash ×${rt.crashCount}`);
        card.append(rtRow);
      }

      const actions = snekbox.makeEl('div', 'service-card__actions');
      if (!service.installed) {
        actions.append(snekbox.button('Cài đặt', () => openInstall(service), disabled, 'quiet'));
      } else {
        if (isRunning) {
          actions.append(snekbox.button('Dừng', () => snekbox.mutate(() => window.api.stop(service.id), `Đã dừng ${service.name}`), disabled));
          const restartBtn = snekbox.button('↻', () => snekbox.mutate(() => window.api.restart(service.id), `Đã khởi động lại ${service.name}`), disabled, 'quiet');
          restartBtn.title = 'Khởi động lại';
          actions.append(restartBtn);
        } else {
          actions.append(snekbox.button('Chạy', () => snekbox.mutate(() => window.api.start(service.id), `Đã chạy ${service.name}`), disabled, 'primary'));
        }
        if (service.id === 'apache' && isRunning) {
          const openBtn = snekbox.button('↗', () => snekbox.request(() => window.api.openUrl(`http://localhost:${data.settings.apachePort || 80}/`)), false, 'quiet');
          openBtn.title = 'Mở Localhost';
          actions.append(openBtn);
        }
        if (service.id === 'mailpit' && isRunning) {
          const openBtn = snekbox.button('↗', () => snekbox.request(() => window.api.openUrl('http://127.0.0.1:8025/')), false, 'quiet');
          openBtn.title = 'Mở Mailpit';
          actions.append(openBtn);
        }
        actions.append(snekbox.button('Log', () => snekbox.modules.logs?.openFor(service.id), false, 'quiet'));
        if (isError) {
          actions.append(snekbox.button('AI', () => snekbox.askAi(`Kiểm tra lỗi dịch vụ ${service.id}`), false, 'quiet'));
        }
      }

      card.append(actions);
      return card;
    }));
  }

  function init() {
    document.querySelector('#reload-registry')?.addEventListener('click', () => snekbox.mutate(() => window.api.reloadRegistry(), 'Đã nạp lại dịch vụ.'));
    document.querySelector('#start-all')?.addEventListener('click', () => snekbox.mutate(() => window.api.startAll(), 'Đã chạy tất cả dịch vụ.'));
    document.querySelector('#stop-all')?.addEventListener('click', () => snekbox.mutate(() => window.api.stopAll(), 'Đã dừng tất cả dịch vụ.'));
    document.querySelector('#ports-scan-btn')?.addEventListener('click', scanPorts);
    document.querySelector('#php-ext-refresh')?.addEventListener('click', loadPhpExtensions);
    document.querySelector('#php-ext-runtime')?.addEventListener('change', loadPhpExtensions);
    document.querySelector('#php-ext-search')?.addEventListener('input', renderPhpExtGrid);
    document.querySelectorAll('[data-svc-tab]').forEach(btn => {
      btn.addEventListener('click', () => switchSvcTab(btn.dataset.svcTab));
    });
    document.querySelectorAll('[data-edit-config]').forEach(btn => {
      btn.addEventListener('click', () => openConfigEditor(btn.dataset.editConfig));
    });
    document.querySelector('#quick-add')?.addEventListener('submit', event => {
      event.preventDefault();
      const id = document.querySelector('#quick-add-service')?.value;
      const svc = snekbox.state.current?.services?.find(s => s.id === id);
      if (svc) openInstall(svc);
    });
    document.querySelector('#install-cancel')?.addEventListener('click', () => document.querySelector('#install-dialog')?.close());
    document.querySelector('#install-local')?.addEventListener('click', () => {
      document.querySelector('#install-dialog')?.close();
      runInstall('');
    });
    document.querySelector('#install-form')?.addEventListener('submit', event => {
      event.preventDefault();
      const url = document.querySelector('#download-url').value.trim();
      document.querySelector('#install-dialog')?.close();
      runInstall(url);
    });
    switchSvcTab('overview');
  }

  function onShow() {
    refreshRuntimeMetrics();
    scanPorts();
    if (activeTab === 'php-ext') loadPhpExtensions();
  }

  snekbox.modules.services = { init, render, onShow, openInstall, refreshRuntimeMetrics, openConfigEditor, switchSvcTab };
})();
