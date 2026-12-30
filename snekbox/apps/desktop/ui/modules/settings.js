(() => {
  const snekbox = window.SnekBox;
  let healthSignature = '';
  let themePreview = null;
  let savedTheme = null;

  function syncTheme(theme, force = false) {
    if (force || (savedTheme !== null && savedTheme !== theme)) themePreview = null;
    savedTheme = theme;
    const select = document.querySelector('#ui-theme');
    if (select) select.value = themePreview || theme;
  }

  function cancelThemePreview() {
    themePreview = null;
    const theme = snekbox.state.current?.settings?.theme || 'dark';
    syncTheme(theme, true);
    snekbox.applyTheme(theme);
  }

  function switchSubTab(tab) {
    const target = ['general', 'runtime', 'license', 'health'].includes(tab) ? tab : 'general';
    document.querySelectorAll('[data-set-tab]').forEach(btn => {
      const active = btn.dataset.setTab === target;
      btn.classList.toggle('sub-tab--active', active);
      btn.setAttribute('aria-selected', String(active));
    });
    ['general', 'runtime', 'license', 'health'].forEach(key => {
      const pane = document.querySelector(`#set-pane-${key}`);
      if (pane) pane.hidden = key !== target;
    });
  }

  function syncConditionalFields() {
    const customWrap = document.querySelector('#custom-editor-wrap');
    if (customWrap) customWrap.hidden = document.querySelector('#default-editor')?.value !== 'custom';
    const mysqlWrap = document.querySelector('#mysql-version-wrap');
    if (mysqlWrap) mysqlWrap.hidden = document.querySelector('#database-server')?.value !== 'mysql';
  }

  function renderPhpRuntimes(data, selected) {
    const select = document.querySelector('#php-runtime');
    const phps = (data.services || []).filter(item => item.kind === 'php');
    if (selected && !phps.some(rt => rt.id === selected)) {
      phps.push({ id: selected, name: selected, installed: false });
    }
    select.replaceChildren(...phps.map(rt => {
      const option = snekbox.makeEl('option', 'field__option', rt.name + (rt.installed ? '' : ' (chưa cài)'));
      option.value = rt.id;
      option.disabled = !rt.installed;
      return option;
    }));
    select.value = selected;
  }

  async function refreshPhpRuntimes(manual = false) {
    const button = document.querySelector('#refresh-php-runtimes');
    if (button.disabled) return;
    button.disabled = true;
    try {
      const data = manual
        ? await snekbox.invokeData(() => window.api.refreshPhpRuntimes())
        : (await window.api.refreshPhpRuntimes().catch(() => null))?.data;
      if (data) {
        const selected = document.querySelector('#php-runtime').value || data.settings.phpRuntime;
        snekbox.renderAll(data);
        renderPhpRuntimes(data, selected);
        if (manual) snekbox.toast('Đã quét lại thư mục PHP.', 'success');
      }
    } finally {
      button.disabled = false;
    }
  }

  function renderHealth(health) {
    if (!health) return;
    const sig = JSON.stringify(health);
    if (sig === healthSignature) return;
    healthSignature = sig;
    const failures = (health.results || []).filter(r => !r.ok);
    const okCount = health.results.length - failures.length;
    const pct = health.results.length ? Math.round((okCount / health.results.length) * 100) : 0;
    const warning = document.querySelector('#health-warning');
    if (warning) {
      warning.textContent = failures.length ? `${failures.length} cảnh báo sức khỏe — bấm để xem.` : '';
      warning.hidden = !failures.length;
    }
    const pill = document.querySelector('#set-health-pill');
    if (pill) {
      pill.textContent = String(failures.length);
      pill.hidden = !failures.length;
    }
    const meta = document.querySelector('#health-meta');
    if (meta) {
      meta.className = `status ${failures.length ? 'status--installed' : 'status--running'}`;
      meta.textContent = `${okCount} / ${health.results.length} ổn định`;
    }
    const fill = document.querySelector('#health-fill');
    if (fill) fill.style.inlineSize = `${pct}%`;
    const list = document.querySelector('#health-list');
    if (!list) return;
    list.replaceChildren(...health.results.map(item => {
      const row = snekbox.makeEl('li', 'health-item' + (item.ok ? '' : ' health-item--warn'));
      const dot = snekbox.makeEl('span', `health-item__dot ${item.ok ? 'health-item__dot--ok' : 'health-item__dot--warn'}`);
      dot.setAttribute('aria-hidden', 'true');
      const body = snekbox.makeEl('div', 'health-item__body');
      body.append(
        snekbox.makeEl('strong', 'health-item__title', item.title),
        snekbox.makeEl('span', 'health-item__detail', item.detail)
      );
      row.append(dot, body);
      if (!item.ok) {
        row.append(snekbox.button('Hỏi AI', () => snekbox.askAi(`Khắc phục cảnh báo: ${item.title} - ${item.detail}`), false, 'quiet'));
      }
      return row;
    }));
  }

  async function fillSettings() {
    const data = snekbox.state.current;
    if (!data) return;
    const s = data.settings;
    document.querySelector('#apache-port').value = s.apachePort;
    document.querySelector('#apache-ssl-port').value = s.apacheSslPort;
    document.querySelector('#mysql-port').value = s.mysqlPort;
    document.querySelector('#database-server').value = s.databaseServer;
    document.querySelector('#site-tld').value = s.tld;
    syncTheme(s.theme || 'dark');
    document.querySelector('#default-editor').value = s.defaultEditor || 'vscode';
    document.querySelector('#custom-editor-path').value = s.customEditorPath || '';
    document.querySelector('#backup-retention').value = s.backupRetention || 10;
    document.querySelector('#https-all-sites').checked = Boolean(s.httpsAllSites);
    document.querySelector('#compact-mode').checked = Boolean(s.compactMode);
    document.querySelector('#auto-restart-services').checked = Boolean(s.autoRestartServices);
    document.querySelector('#launch-at-login').checked = Boolean(s.launchAtLogin);
    document.querySelector('#close-to-tray').checked = Boolean(s.closeToTray);
    document.querySelector('#start-minimized').checked = Boolean(s.startMinimized);
    document.querySelector('#vip-key').value = s.vipKey || '';

    const mysqlSelect = document.querySelector('#mysql-version');
    const mysqlVersions = data.mysqlVersions || ['mysql84'];
    mysqlSelect.replaceChildren(...mysqlVersions.map(v => {
      const opt = snekbox.makeEl('option', 'field__option', v);
      opt.value = v;
      return opt;
    }));
    mysqlSelect.value = mysqlVersions.includes(s.mysqlVersion) ? s.mysqlVersion : mysqlVersions[0];

    renderPhpRuntimes(data, s.phpRuntime);
    const phpRefresh = refreshPhpRuntimes();

    const nodeSelect = document.querySelector('#node-version');
    const nodeRes = await window.api.nodeVersions().catch(() => null);
    const nodeVers = nodeRes?.ok ? nodeRes.data : ['node22'];
    nodeSelect.replaceChildren(...nodeVers.map(v => {
      const opt = snekbox.makeEl('option', 'field__option', v);
      opt.value = v;
      return opt;
    }));
    nodeSelect.value = nodeVers.includes(s.nodeVersion) ? s.nodeVersion : nodeVers[0];

    const autostartList = document.querySelector('#autostart-list');
    const runnables = (data.services || []).filter(item => item.type === 'service');
    autostartList.replaceChildren(...runnables.map(svc => {
      const label = snekbox.makeEl('label', 'check-item');
      const input = document.createElement('input');
      input.type = 'checkbox';
      input.className = 'check-item__input';
      input.value = svc.id;
      input.checked = (s.autostart || []).includes(svc.id);
      label.append(input, snekbox.makeEl('span', 'check-item__label', svc.name));
      return label;
    }));
    syncConditionalFields();
    await phpRefresh;
  }

  function init() {
    document.querySelector('#refresh-php-runtimes')?.addEventListener('click', () => refreshPhpRuntimes(true));
    document.querySelector('#ui-theme')?.addEventListener('change', event => {
      themePreview = event.target.value;
      snekbox.applyTheme(themePreview);
    });
    document.querySelector('#cancel-theme-preview')?.addEventListener('click', cancelThemePreview);
    document.querySelectorAll('[data-set-tab]').forEach(btn => {
      btn.addEventListener('click', () => switchSubTab(btn.dataset.setTab));
    });
    document.querySelector('#health-warning')?.addEventListener('click', () => switchSubTab('health'));
    document.querySelector('#default-editor')?.addEventListener('change', syncConditionalFields);
    document.querySelector('#database-server')?.addEventListener('change', syncConditionalFields);
    document.querySelector('#vip-get-key-btn')?.addEventListener('click', () => {
      snekbox.request(() => window.api.openUrl('https://thanhliem2208.github.io/devtool/#get-key'));
    });
    document.querySelector('#vip-key-toggle')?.addEventListener('click', () => {
      const input = document.querySelector('#vip-key');
      const btn = document.querySelector('#vip-key-toggle');
      if (!input || !btn) return;
      const reveal = input.type === 'password';
      input.type = reveal ? 'text' : 'password';
      btn.textContent = reveal ? 'Ẩn' : 'Hiện';
    });

    document.querySelector('#settings-form')?.addEventListener('submit', async event => {
      event.preventDefault();
      const apachePort = Number(document.querySelector('#apache-port').value);
      const apacheSslPort = Number(document.querySelector('#apache-ssl-port').value);
      const mysqlPort = Number(document.querySelector('#mysql-port').value);
      const tld = document.querySelector('#site-tld').value.trim().toLowerCase();
      const validPort = p => Number.isInteger(p) && p >= 1 && p <= 65535;
      if (!validPort(apachePort) || !validPort(apacheSslPort) || !validPort(mysqlPort)) {
        switchSubTab('runtime');
        snekbox.toast('Cổng phải là số nguyên từ 1 đến 65535.', 'warning');
        return;
      }
      if (!/^[a-z0-9]([a-z0-9-]*[a-z0-9])?$/.test(tld) || tld.length > 63) {
        switchSubTab('runtime');
        snekbox.toast('Đuôi domain không hợp lệ (chỉ a-z, 0-9, dấu gạch ngang).', 'warning');
        return;
      }
      const autostart = [...document.querySelectorAll('#autostart-list .check-item__input:checked')].map(el => el.value);
      const payload = {
        apachePort,
        apacheSslPort,
        mysqlPort,
        databaseServer: document.querySelector('#database-server').value,
        mysqlVersion: document.querySelector('#mysql-version').value,
        tld,
        phpRuntime: document.querySelector('#php-runtime').value,
        nodeVersion: document.querySelector('#node-version').value,
        theme: document.querySelector('#ui-theme').value,
        defaultEditor: document.querySelector('#default-editor').value,
        customEditorPath: document.querySelector('#custom-editor-path').value.trim(),
        backupRetention: Number(document.querySelector('#backup-retention').value) || 10,
        httpsAllSites: document.querySelector('#https-all-sites').checked,
        compactMode: document.querySelector('#compact-mode').checked,
        autoRestartServices: document.querySelector('#auto-restart-services').checked,
        launchAtLogin: document.querySelector('#launch-at-login').checked,
        closeToTray: document.querySelector('#close-to-tray').checked,
        startMinimized: document.querySelector('#start-minimized').checked,
        vipKey: document.querySelector('#vip-key').value.trim(),
        autostart
      };
      const saved = await snekbox.mutate(() => window.api.setSettings(payload), 'Đã lưu cài đặt.');
      if (saved) {
        syncTheme(saved.theme || 'dark', true);
        snekbox.applyTheme(saved.theme);
        snekbox.applyCompact(saved.compactMode);
      }
    });

    document.querySelector('#run-health')?.addEventListener('click', () => snekbox.mutate(() => window.api.health(), 'Đã kiểm tra sức khỏe hệ thống.'));
    document.querySelector('#export-diagnostics')?.addEventListener('click', async () => {
      const res = await snekbox.invokeData(() => window.api.exportDiagnostics());
      if (res?.filePath) snekbox.toast(`Đã xuất báo cáo lỗi: ${res.filePath}`, 'success');
    });
    document.querySelector('#export-profile')?.addEventListener('click', async () => {
      const file = await snekbox.invokeData(() => window.api.exportProfile());
      if (file) snekbox.toast(`Đã xuất cấu hình: ${file}`, 'success');
    });
    document.querySelector('#import-profile')?.addEventListener('click', async () => {
      const preview = await snekbox.invokeData(() => window.api.previewProfile());
      if (!preview) return;
      const body = document.querySelector('#profile-preview');
      body.replaceChildren(...Object.entries(preview.settings || {}).map(([k, v]) => {
        const tr = snekbox.makeEl('tr', 'data-table__row');
        tr.append(snekbox.makeEl('td', 'data-table__cell', k), snekbox.makeEl('td', 'data-table__cell', String(v)));
        return tr;
      }));
      document.querySelector('#profile-dialog')?.showModal();
    });
    document.querySelector('#profile-cancel')?.addEventListener('click', () => document.querySelector('#profile-dialog')?.close());
    document.querySelector('#profile-form')?.addEventListener('submit', async event => {
      event.preventDefault();
      document.querySelector('#profile-dialog')?.close();
      await snekbox.mutate(() => window.api.applyProfile([]), 'Đã nhập cấu hình.');
    });
    document.querySelector('#check-update-btn')?.addEventListener('click', async event => {
      const btn = event.currentTarget;
      const originalText = btn.textContent;
      btn.disabled = true;
      btn.textContent = 'Đang kiểm tra...';
      try {
        const res = await snekbox.invokeData(() => window.api.checkUpdate());
        if (!res) return;
        if (!res.hasUpdate) {
          snekbox.toast(`Bạn đang dùng bản mới nhất (v${res.currentVersion}).`, 'success');
          return;
        }
        const notes = (res.notes || '').trim();
        const detail = notes ? `\n\n${notes.slice(0, 320)}` : '';
        if (res.assetUrl && window.api.installUpdate) {
          const sizeMb = res.assetSize ? ` (${(res.assetSize / (1024 * 1024)).toFixed(1)} MB)` : '';
          snekbox.modal.confirmAction({
            title: `Có bản cập nhật v${res.latestVersion}`,
            description: `Phiên bản hiện tại: v${res.currentVersion}. Tải và cài đặt bản mới${sizeMb}? Ứng dụng sẽ tự đóng khi bộ cài chạy.${detail}`,
            confirmLabel: 'Tải & cài đặt',
            onConfirm: async () => {
              snekbox.toast(`Đang tải bản cập nhật v${res.latestVersion}...`, 'info', 6000);
              const installRes = await snekbox.invokeData(() => window.api.installUpdate(res.assetUrl, res.assetName));
              if (!installRes && res.downloadUrl) {
                window.api.openUrl?.(res.downloadUrl);
              }
            }
          });
        } else if (res.downloadUrl) {
          snekbox.modal.confirmAction({
            title: `Có bản cập nhật v${res.latestVersion}`,
            description: `Phiên bản hiện tại: v${res.currentVersion}. Mở trang GitHub Releases để tải bản mới?${detail}`,
            confirmLabel: 'Mở trang tải',
            onConfirm: () => window.api.openUrl?.(res.downloadUrl)
          });
        } else {
          snekbox.toast(`Có bản mới v${res.latestVersion}!`, 'info', 5000);
        }
      } finally {
        btn.disabled = false;
        btn.textContent = originalText;
      }
    });
    document.querySelectorAll('[data-reset-mod]').forEach(btn => {
      btn.addEventListener('click', () => {
        const mod = btn.dataset.resetMod;
        snekbox.modal.confirmAction({
          title: 'Khôi phục mặc định',
          description: `Bạn có chắc muốn đặt lại module "${mod}" về mặc định?`,
          onConfirm: async () => {
            await snekbox.mutate(() => window.api.resetModule(mod), `Đã đặt lại module ${mod}.`);
            fillSettings();
          }
        });
      });
    });
  }

  snekbox.modules.settings = { init, fillSettings, renderHealth, openTab: switchSubTab, syncTheme, cancelThemePreview, previewTheme: () => themePreview };
})();
