(() => {
  const snekbox = window.SnekBox;
  let info = null;
  let presets = [];
  let step = 1;
  let customDbName = false;
  let pickedZipPath = '';
  let sourceOverride = null;
  let scanRequest = 0;
  let scanning = false;
  let scanFailed = false;
  let review = null;
  let completion = null;
  let working = false;

  function normProj(v) {
    return String(v || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/[đĐ]/g, 'd').toLowerCase().replace(/\s+/g, '_').replace(/[^a-z0-9_-]+/g, '_').replace(/_+/g, '_').replace(/^_+|_+$/g, '');
  }

  function currentParent() {
    const mode = document.querySelector('#scaffold-parent-mode').value;
    if (mode === 'root') return '';
    if (mode === 'new') return normProj(document.querySelector('#scaffold-parent-new').value);
    return document.querySelector('#scaffold-parent-select').value || '';
  }

  function updateStepUi() {
    document.querySelectorAll('[data-wiz-step]').forEach(btn => {
      const n = Number(btn.dataset.wizStep);
      btn.classList.toggle('wizard-step--active', n === step);
      btn.classList.toggle('wizard-step--done', n < step);
    });
    document.querySelectorAll('[data-wiz-pane]').forEach(pane => {
      pane.hidden = Number(pane.dataset.wizPane) !== step;
    });
    document.querySelector('#scaffold-prev-btn').hidden = step === 1 || Boolean(completion);
    document.querySelector('#scaffold-next-btn').hidden = step === 4 || Boolean(completion);
    document.querySelector('#scaffold-submit-btn').hidden = step !== 4 || Boolean(completion);
    document.querySelector('#scaffold-confirm-options').hidden = Boolean(completion);
    document.querySelector('#scaffold-close-btn').textContent = completion ? 'Đóng' : 'Hủy';
    if (completion) renderCompletion();
    else if (step === 4) renderSummary();
  }

  function destinationPath(project) {
    const root = info?.www;
    if (!root) return '';
    const separator = root.includes('\\') ? '\\' : '/';
    const suffix = [currentParent(), project].filter(Boolean).join(separator);
    return suffix ? root.replace(/[\\/]+$/, '') + separator + suffix : root;
  }

  function projectUrls(project, parent) {
    const accessMode = document.querySelector('#scaffold-access-mode').value;
    const useHttps = info?.httpsAllSites || document.querySelector('#scaffold-https').checked;
    const siteName = project.replace(/[_-]+/g, '-').replace(/^-|-$/g, '').slice(0, 63).replace(/-$/, '');
    const port = accessMode === 'path' ? info?.apachePort : (useHttps ? info?.apacheSslPort : info?.apachePort);
    const suffix = port && port !== (accessMode !== 'path' && useHttps ? 443 : 80) ? ':' + port : '';
    const sitePath = accessMode === 'path'
      ? '/' + [parent, project].filter(Boolean).map(encodeURIComponent).join('/') + '/'
      : '/';
    const origin = accessMode === 'path'
      ? 'http://localhost' + suffix
      : (useHttps ? 'https://' : 'http://') + (siteName || 'localhost') + '.' + (info?.tld || 'test') + suffix;
    return { siteName, sitePath, appUrl: origin + '${SITE_PATH}', previewUrl: project ? origin + sitePath : '—' };
  }

  function selectedSource() {
    const type = document.querySelector('#scaffold-source-type').value;
    if (type === 'zip') return pickedZipPath || document.querySelector('#scaffold-source-zip').value;
    if (type === 'folder') return document.querySelector('#scaffold-source-folder').value;
    if (type === 'git') return document.querySelector('#scaffold-git-url').value.trim();
    return '';
  }

  function computePreview() {
    const project = normProj(document.querySelector('#scaffold-project-name').value);
    const parent = currentParent();
    document.querySelector('#scaffold-path-preview').textContent = destinationPath(project) || 'Chưa có đường dẫn';
    document.querySelector('#scaffold-parent-status').textContent = parent ? `Nhóm: ${parent}` : 'Thư mục gốc';

    if (!customDbName) {
      const db = (parent && project ? `${parent}_${project}` : project).replace(/[^a-zA-Z0-9_-]+/g, '_').slice(0, 64);
      document.querySelector('#scaffold-db-name').value = db;
    }

    const { sitePath, appUrl, previewUrl } = projectUrls(project, parent);
    const dbName = document.querySelector('#scaffold-db-name').value.trim();
    const dbHost = document.querySelector('#scaffold-db-host').value.trim() || '127.0.0.1';
    const dbPort = document.querySelector('#scaffold-db-port').value.trim() || '3306';
    const randKey = document.querySelector('#scaffold-random-key').value.trim();

    const lines = [
      `RANDOMKEY=${randKey}`, `SITE_PATH=${sitePath}`, `APP_URL="${appUrl}"`,
      `DB_HOST=${dbHost}`, `DB_PORT=${dbPort}`
    ];
    if (document.querySelector('#scaffold-db-mode').value !== 'none') lines.push(`DB_DATABASE=${dbName}`);

    document.querySelector('#scaffold-env-preview').textContent = lines.join('\n').trim();
    document.querySelector('#scaffold-domain-preview').textContent = previewUrl;
    document.querySelector('#scaffold-db-preview').textContent = document.querySelector('#scaffold-db-mode').value === 'none' ? '(Không tạo DB)' : (dbName || '—');
  }

  function renderSummary() {
    const list = document.querySelector('#scaffold-summary-list');
    const rows = [
      ['Thư mục dự án', document.querySelector('#scaffold-path-preview').textContent],
      ['Cách chọn thư mục cha', document.querySelector('#scaffold-parent-mode').selectedOptions[0]?.textContent],
      ['Domain', document.querySelector('#scaffold-domain-preview').textContent],
      ['PHP Runtime', document.querySelector('#scaffold-php-runtime').value],
      ['Nguồn mã nguồn', selectedSource() || document.querySelector('#scaffold-source-type').selectedOptions[0]?.textContent],
      ['Database', document.querySelector('#scaffold-db-preview').textContent],
      ['Chế độ DB', document.querySelector('#scaffold-db-mode').value],
      ['Ghi đè thư mục', document.querySelector('#scaffold-overwrite').checked ? 'Có' : 'Không']
    ];
    list.replaceChildren(...rows.map(([k, v]) => {
      const row = snekbox.makeEl('div', 'check-row');
      row.append(snekbox.makeEl('strong', 'validator-item__title', k), snekbox.makeEl('span', 'inline-code', v));
      return row;
    }));
  }

  function renderPresets() {
    const wrap = document.querySelector('#scaffold-presets');
    if (!wrap) return;
    wrap.replaceChildren(...presets.map(p => {
      const btn = snekbox.makeEl('button', 'preset-chip', p.name);
      btn.type = 'button';
      btn.title = p.description || '';
      btn.addEventListener('click', () => applyPreset(p));
      return btn;
    }));
  }

  function applyPreset(preset) {
    if (!preset) return;
    const phpSel = document.querySelector('#scaffold-php-runtime');
    if (!phpSel.disabled && [...phpSel.options].some(o => o.value === preset.phpRuntime)) phpSel.value = preset.phpRuntime;
    document.querySelector('#scaffold-source-type').value = preset.sourceType || 'folder';
    document.querySelector('#scaffold-db-mode').value = preset.dbMode || 'empty';
    document.querySelector('#scaffold-access-mode').value = info?.externalRoot ? 'vhost' : (preset.accessMode || 'vhost');
    document.querySelector('#scaffold-speed-mode').value = preset.speedMode || 'turbo';
    if (preset.sqlFile && info?.sources?.sqlSamples) {
      const match = info.sources.sqlSamples.find(s => s.name === preset.sqlFile || s.path === preset.sqlFile);
      if (match) {
        document.querySelector('#scaffold-sql-select').value = match.path;
        document.querySelector('#scaffold-sql-path').value = match.path;
      }
    }
    syncSourceRows();
    syncDbRows();
    computePreview();
    snekbox.toast(`Đã áp dụng preset "${preset.name}".`, 'info');
  }

  function syncParentRows() {
    const mode = document.querySelector('#scaffold-parent-mode').value;
    document.querySelector('#scaffold-parent-select').hidden = mode !== 'existing';
    document.querySelector('#scaffold-parent-new').hidden = mode !== 'new';
    const input = document.querySelector('#scaffold-parent-new');
    if (mode === 'new' && !input.value && info?.currentMonth && !info.parents.includes(info.currentMonth)) {
      input.placeholder = 'Ví dụ: ' + info.currentMonth;
    }
    computePreview();
  }

  function syncSourceRows() {
    const type = document.querySelector('#scaffold-source-type').value;
    document.querySelector('#scaffold-source-folder').hidden = type !== 'folder';
    document.querySelector('#scaffold-source-zip').hidden = type !== 'zip';
    document.querySelector('#scaffold-zip-pick-row').hidden = type !== 'zip';
    document.querySelector('#scaffold-git-row').hidden = type !== 'git';
    document.querySelector('#scaffold-speed-mode').hidden = type !== 'folder';
  }

  async function syncDbRows() {
    const mode = document.querySelector('#scaffold-db-mode').value;
    document.querySelector('#scaffold-sql-sample-row').hidden = mode !== 'sample';
    document.querySelector('#scaffold-sql-row').hidden = mode !== 'sample';
    document.querySelector('#scaffold-clone-db-row').hidden = mode !== 'clone';
    if (mode === 'clone') {
      const sel = document.querySelector('#scaffold-clone-db-select');
      const previous = sel.value;
      sel.replaceChildren();
      const dbs = await snekbox.invokeData(() => window.api.databases());
      if (document.querySelector('#scaffold-db-mode').value !== mode) return;
      const items = Array.isArray(dbs) ? dbs : [];
      sel.replaceChildren(...['', ...items].map(name => Object.assign(
        snekbox.makeEl('option', 'field__option', name || 'Chọn database nguồn'), { value: name }
      )));
      if (items.includes(previous)) sel.value = previous;
    }
    computePreview();
  }

  async function open() {
    const dialog = document.querySelector('#scaffold-dialog');
    if (dialog.open || working) return;
    const request = ++scanRequest;
    const res = await snekbox.invokeData(() => window.api.scaffoldInfo());
    if (!res || request !== scanRequest) return;
    const presetResult = await window.api.presetsList().catch(() => null);
    if (request !== scanRequest || dialog.open) return;
    info = res;
    presets = presetResult?.data || [];
    document.querySelector('#scaffold-form').reset();
    step = 1;
    review = null;
    completion = null;
    customDbName = false;
    pickedZipPath = '';

    sourceOverride = null;
    scanning = false;
    scanFailed = false;
    document.querySelector('#scaffold-parent-new').value = '';
    document.querySelector('#scaffold-zip-picked-label').textContent = '';
    const phpSel = document.querySelector('#scaffold-php-runtime');
    const phps = (snekbox.state.current?.services || []).filter(s => s.kind === 'php' && s.installed);
    phpSel.replaceChildren(...phps.map(rt => Object.assign(snekbox.makeEl('option', 'field__option', rt.name), { value: rt.id })));
    const defaultPhp = snekbox.state.current?.settings?.phpRuntime;
    phpSel.value = phps.some(rt => rt.id === defaultPhp) ? defaultPhp : (phps[0]?.id || '');
    renderDirectories(res, true);
    document.querySelector('#scaffold-source-type').value = res.sources?.folders?.length ? 'folder' : 'blank';
    document.querySelector('#scaffold-db-name').readOnly = true;
    document.querySelector('#scaffold-db-custom-toggle').textContent = 'Tùy chỉnh tên DB';
    document.querySelector('#scaffold-retry-btn').hidden = true;

    const sqlSel = document.querySelector('#scaffold-sql-select');
    sqlSel.replaceChildren(...(res.sources?.sqlSamples || []).map(s => Object.assign(snekbox.makeEl('option', 'field__option', s.label), { value: s.path })));
    sqlSel.value = res.sources?.defaultSql || '';
    document.querySelector('#scaffold-sql-path').value = sqlSel.value;

    document.querySelector('#scaffold-db-port').value = String(res.mysqlPort || 3306);
    document.querySelector('#scaffold-random-key').value = res.randomKey || '';
    document.querySelector('#scaffold-progress-box').hidden = true;

    renderPresets();
    syncParentRows();
    syncSourceRows();
    syncDbRows();
    updateStepUi();
    computePreview();
    dialog.showModal();
  }

  function renderDirectories(res, reset) {
    const parents = res.parents || [];
    const mode = document.querySelector('#scaffold-parent-mode');
    const parentSelect = document.querySelector('#scaffold-parent-select');
    const setOptions = (select, items, placeholder) => {
      const previous = reset ? '' : select.value;
      const options = [{ label: placeholder, value: '' }, ...items];
      select.replaceChildren(...options.map(item => Object.assign(snekbox.makeEl('option', 'field__option', item.label), { value: item.value })));
      select.value = items.some(item => item.value === previous) ? previous : '';
    };
    setOptions(parentSelect, parents.map(name => ({ label: name, value: name })), parents.length ? 'Chọn thư mục cha' : 'Chưa có thư mục nhóm');
    mode.querySelector('[value="existing"]').disabled = !parents.length;
    if (reset) {
      mode.value = parents.includes(res.currentMonth) ? 'existing' : 'root';
      parentSelect.value = parents.includes(res.currentMonth) ? res.currentMonth : '';
    }
    if (!parents.length && mode.value === 'existing') mode.value = 'root';
    const sources = res.sources || {};
    setOptions(document.querySelector('#scaffold-source-folder'), (sources.folders || []).map(item => ({ label: item.label, value: item.path })), sources.folders?.length ? 'Chọn dự án nguồn' : 'Chưa có dự án nguồn');
    setOptions(document.querySelector('#scaffold-source-zip'), (sources.zips || []).map(item => ({ label: item.name, value: item.path })), sources.zips?.length ? 'Chọn ZIP mẫu' : 'Chưa có ZIP mẫu');
    document.querySelector('#scaffold-destination-root').textContent = res.www || 'Cần mở bằng ứng dụng desktop';
    document.querySelector('#scaffold-source-root').textContent = res.sourceRoot || 'Chưa có gốc nguồn';
    const access = document.querySelector('#scaffold-access-mode');
    access.querySelector('[value="path"]').disabled = Boolean(res.externalRoot);
    if (res.externalRoot) access.value = 'vhost';
    syncAccessMode();
    syncParentRows();
  }

  async function scanDirectories(destination, source) {
    const request = ++scanRequest;
    scanning = true;
    const res = await snekbox.invokeData(() => window.api.scaffoldInfo(destination, source));
    if (request !== scanRequest || !document.querySelector('#scaffold-dialog').open) return;
    scanning = false;
    scanFailed = !res;
    if (!res) return;
    sourceOverride = source;
    if (info.sourceRoot !== res.sourceRoot) {
      pickedZipPath = '';
      document.querySelector('#scaffold-zip-picked-label').textContent = '';
    }
    if (info.www !== res.www) document.querySelector('#scaffold-parent-select').value = '';
    info = res;
    renderDirectories(res, false);
  }

  function syncAccessMode() {
    const isPath = document.querySelector('#scaffold-access-mode').value === 'path';
    const php = document.querySelector('#scaffold-php-runtime');
    php.disabled = isPath;
    if (isPath) php.value = snekbox.state.current?.settings?.phpRuntime || '';
    const https = document.querySelector('#scaffold-https');
    https.disabled = isPath || Boolean(info?.httpsAllSites);
    if (!isPath && info?.httpsAllSites) https.checked = true;
    const syncHosts = document.querySelector('#scaffold-autosync');
    syncHosts.disabled = isPath;
    computePreview();
  }

  function validateThrough(lastStep) {
    const type = document.querySelector('#scaffold-source-type').value;
    const mode = document.querySelector('#scaffold-parent-mode').value;
    const dbMode = document.querySelector('#scaffold-db-mode').value;
    let message = '';
    if (scanning || scanFailed || !info?.www) message = 'Hãy chọn hoặc làm mới thư mục gốc trước khi tiếp tục.';
    else if (!/[a-z0-9]/.test(normProj(document.querySelector('#scaffold-project-name').value))) message = 'Vui lòng nhập tên dự án hợp lệ.';
    else if (mode !== 'root' && !currentParent()) message = 'Vui lòng chọn hoặc nhập thư mục cha.';
    else if (!document.querySelector('#scaffold-php-runtime').value) message = 'Hãy cài một phiên bản PHP cho dự án.';
    else if (lastStep >= 2 && type !== 'blank' && !selectedSource()) message = 'Vui lòng chọn mã nguồn.';
    else if (lastStep >= 3 && dbMode === 'sample' && !document.querySelector('#scaffold-sql-path').value.trim()) message = 'Vui lòng chọn tệp SQL.';
    else if (lastStep >= 3 && dbMode === 'clone' && !document.querySelector('#scaffold-clone-db-select').value) message = 'Vui lòng chọn DB nguồn.';
    else if (lastStep >= 3 && dbMode !== 'none' && !/^[a-z0-9_-]{1,64}$/i.test(document.querySelector('#scaffold-db-name').value.trim())) message = 'Tên database phải có từ 1 đến 64 ký tự chữ, số, gạch ngang hoặc gạch dưới.';
    if (message) snekbox.toast(message, 'warning');
    return !message;
  }

  function destinationInput() {
    return {
      destinationRoot: info.www,
      parentMode: document.querySelector('#scaffold-parent-mode').value,
      parent: currentParent(),
      projectName: document.querySelector('#scaffold-project-name').value.trim()
    };
  }

  async function goToStep(target) {
    if (working || completion || target < 1 || target > 4) return;
    if (target > step && !validateThrough(target - 1)) return;
    if (target === 4 && target > step) {
      const openedStep = step;
      const request = scanRequest;
      const input = destinationInput();
      const confirmed = await snekbox.invokeData(() => window.api.scaffoldPreview(input));
      if (!confirmed || step !== openedStep || request !== scanRequest || scanning || scanFailed
        || !document.querySelector('#scaffold-dialog').open
        || JSON.stringify(input) !== JSON.stringify(destinationInput())) return;
      review = { input, confirmed };
      document.querySelector('#scaffold-path-preview').textContent = confirmed;
    } else if (target !== 4) {
      review = null;
    }
    step = target;
    updateStepUi();
  }

  function renderCompletion() {
    const labels = { done: 'Đã xong', error: 'Lỗi', pending: 'Chờ xử lý', skipped: 'Bỏ qua' };
    const { result, tasks } = completion;
    const rows = [
      ['Mã nguồn', result.destDir],
      ['Database', result.dbMode === 'none' ? 'Bỏ qua' : result.dbName],
      ...Object.values(tasks).map(task => [task.label, labels[task.status] + (task.detail ? ' · ' + task.detail : '')]),
      ...(result.warnings || []).map(warning => ['Kiểm tra thư mục', warning])
    ];
    document.querySelector('#scaffold-summary-list').replaceChildren(...rows.map(([label, detail]) => {
      const row = snekbox.makeEl('div', 'check-row');
      row.append(snekbox.makeEl('strong', 'validator-item__title', label), snekbox.makeEl('span', 'inline-code', detail));
      return row;
    }));
    const retry = document.querySelector('#scaffold-retry-btn');
    retry.hidden = !Object.values(tasks).some(task => task.status === 'error');
    retry.disabled = working;
  }

  async function completeScaffold() {
    const { result, sitePatch, tasks, url } = completion;
    const progress = document.querySelector('#scaffold-progress-label');
    const run = async (name, action) => {
      const task = tasks[name];
      if (task.status !== 'pending' && task.status !== 'error') return;
      progress.textContent = task.label;
      try {
        const response = await action();
        if (!response?.ok) throw new Error(response?.error || 'Thao tác thất bại.');
        task.status = 'done';
        task.detail = '';
      } catch (error) {
        task.status = 'error';
        task.detail = error.message;
      }
      renderCompletion();
    };

    await run('site', () => window.api.setSite(sitePatch));
    if (tasks.site.status !== 'done') return;

    await run('hosts', () => window.api.syncHosts());
    await run('composer', () => window.api.projectComposer(result.siteName, ['install']));
    await run('editor', () => window.api.openEditor(result.siteName));

    const needsWeb = ['web', 'admin'].some(name => ['pending', 'error'].includes(tasks[name].status));
    const snapshot = await window.api.state().catch(() => null);
    if (snapshot?.ok) snekbox.renderAll?.(snapshot.data);
    if (!needsWeb) return;

    const webTarget = new URL(url);
    const webReady = () => {
      if (!snapshot?.data?.services?.some(service => service.id === 'apache' && service.state === 'running')) {
        return 'Hãy bật Apache rồi thử lại.';
      }
      if (sitePatch.enabled && snapshot.data.apacheNeedsRestart) return 'Hãy khởi động lại Apache để nạp vhost mới.';
      if (webTarget.hostname !== 'localhost' &&
          !snapshot.data.hosts?.some(host => host.host === webTarget.hostname && host.status === 'ready')) {
        return 'Hãy đồng bộ hosts rồi thử lại.';
      }
      return '';
    };
    const openWeb = target => {
      const error = webReady();
      return error ? { ok: false, error } : window.api.openUrl(target);
    };
    await run('web', () => openWeb(url));
    await run('admin', () => openWeb(new URL('admin', url).href));
  }

  function setWorking(value) {
    working = value;
    document.querySelector('#scaffold-progress-box').hidden = !value;
    document.querySelector('#scaffold-submit-btn').disabled = value;
    document.querySelector('#scaffold-retry-btn').disabled = value;
    document.querySelector('#scaffold-cancel').disabled = value;
    document.querySelector('#scaffold-close-btn').disabled = value;
  }

  function init() {
    document.querySelector('#scaffold-pick-destination')?.addEventListener('click', async () => {
      const picked = await snekbox.invokeData(() => window.api.pickFolder());
      if (picked?.path) await scanDirectories(picked.path, sourceOverride);
    });
    document.querySelector('#scaffold-pick-source')?.addEventListener('click', async () => {
      const picked = await snekbox.invokeData(() => window.api.pickFolder());
      if (picked?.path) await scanDirectories(info.www, picked.path);
    });
    document.querySelector('#scaffold-source-use-destination')?.addEventListener('click', () => scanDirectories(info.www, null));
    document.querySelector('#scaffold-refresh-roots')?.addEventListener('click', () => scanDirectories(info.www, sourceOverride));
    const dialog = document.querySelector('#scaffold-dialog');
    const close = () => { if (!working) dialog.close(); };
    document.querySelector('#scaffold-cancel')?.addEventListener('click', close);
    document.querySelector('#scaffold-close-btn')?.addEventListener('click', close);
    dialog?.addEventListener('cancel', event => { if (working) event.preventDefault(); });
    dialog?.addEventListener('close', () => { scanRequest += 1; });
    document.querySelector('#scaffold-prev-btn')?.addEventListener('click', () => { if (step > 1) goToStep(step - 1); });
    document.querySelector('#scaffold-next-btn')?.addEventListener('click', () => goToStep(step + 1));
    document.querySelectorAll('[data-wiz-step]').forEach(btn => {
      btn.addEventListener('click', () => {
        goToStep(Number(btn.dataset.wizStep));
      });
    });

    ['#scaffold-project-name', '#scaffold-parent-new', '#scaffold-parent-select', '#scaffold-access-mode', '#scaffold-https', '#scaffold-db-name', '#scaffold-db-host', '#scaffold-db-port', '#scaffold-random-key'].forEach(sel => {
      document.querySelector(sel)?.addEventListener('input', computePreview);
      document.querySelector(sel)?.addEventListener('change', computePreview);
    });
    document.querySelector('#scaffold-parent-mode')?.addEventListener('change', syncParentRows);
    document.querySelector('#scaffold-access-mode')?.addEventListener('change', syncAccessMode);
    document.querySelector('#scaffold-overwrite')?.addEventListener('change', renderSummary);
    document.querySelector('#scaffold-source-type')?.addEventListener('change', syncSourceRows);
    document.querySelector('#scaffold-source-zip')?.addEventListener('change', () => {
      pickedZipPath = '';
      document.querySelector('#scaffold-zip-picked-label').textContent = '';
    });
    document.querySelector('#scaffold-db-mode')?.addEventListener('change', syncDbRows);
    document.querySelector('#scaffold-sql-select')?.addEventListener('change', event => {
      document.querySelector('#scaffold-sql-path').value = event.target.value;
    });
    document.querySelector('#scaffold-open-sql-dir')?.addEventListener('click', () => snekbox.request(() => window.api.openPath('sqlSamples')));
    document.querySelector('#scaffold-pick-sql')?.addEventListener('click', async () => {
      const sql = await snekbox.invokeData(() => window.api.pickSql());
      if (sql) document.querySelector('#scaffold-sql-path').value = sql;
    });
    document.querySelector('#scaffold-pick-zip')?.addEventListener('click', async () => {
      const zip = await snekbox.invokeData(() => window.api.pickZip());
      if (zip) {
        pickedZipPath = zip;
        document.querySelector('#scaffold-zip-picked-label').textContent = zip;
      }
    });
    document.querySelector('#scaffold-db-custom-toggle')?.addEventListener('click', () => {
      customDbName = !customDbName;
      document.querySelector('#scaffold-db-name').readOnly = !customDbName;
      document.querySelector('#scaffold-db-custom-toggle').textContent = customDbName ? 'Tự động tên DB' : 'Tùy chỉnh tên DB';
      computePreview();
    });
    document.querySelector('#scaffold-regen-key')?.addEventListener('click', () => {
      const arr = new Uint8Array(16);
      crypto.getRandomValues(arr);
      document.querySelector('#scaffold-random-key').value = [...arr].map(b => b.toString(16).padStart(2, '0')).join('');
      computePreview();
    });
    document.querySelector('#scaffold-copy-env')?.addEventListener('click', () => {
      navigator.clipboard?.writeText(document.querySelector('#scaffold-env-preview').textContent).then(() => snekbox.toast('Đã sao chép các biến cấu hình.', 'success'));
    });
    document.querySelector('#scaffold-save-preset-btn')?.addEventListener('click', () => {
      snekbox.modal.promptText({
        title: 'Lưu Preset mới',
        label: 'Tên preset',
        placeholder: 'Ví dụ: NASANI Corporate',
        confirmLabel: 'Lưu',
        onSubmit: async name => {
          const saved = await snekbox.invokeData(() => window.api.presetsSave({
            name,
            phpRuntime: document.querySelector('#scaffold-php-runtime').value,
            sourceType: document.querySelector('#scaffold-source-type').value,
            sourcePath: document.querySelector('#scaffold-source-folder').value,
            dbMode: document.querySelector('#scaffold-db-mode').value,
            sqlFile: document.querySelector('#scaffold-sql-path').value,
            accessMode: document.querySelector('#scaffold-access-mode').value,
            speedMode: document.querySelector('#scaffold-speed-mode').value
          }));
          if (saved) {
            presets = (await window.api.presetsList().catch(() => null))?.data || presets;
            renderPresets();
            snekbox.toast(`Đã lưu preset "${name}".`, 'success');
          }
        }
      });
    });

    document.querySelector('#scaffold-retry-btn')?.addEventListener('click', async () => {
      if (working || !completion) return;
      setWorking(true);
      try {
        await completeScaffold();
      } finally {
        setWorking(false);
        renderCompletion();
      }
    });

    document.querySelector('#scaffold-form')?.addEventListener('submit', async event => {
      event.preventDefault();
      if (working || completion || step !== 4 || !review || !validateThrough(3)) return;
      if (JSON.stringify(review.input) !== JSON.stringify(destinationInput())) {
        snekbox.toast('Đường dẫn đích đã thay đổi. Hãy quay lại để xác nhận.', 'warning');
        return;
      }
      const sourceType = document.querySelector('#scaffold-source-type').value;
      const { projectName, parent } = review.input;
      const dbName = document.querySelector('#scaffold-db-name').value.trim();
      const dbMode = document.querySelector('#scaffold-db-mode').value;
      const accessMode = document.querySelector('#scaffold-access-mode').value;
      const useHttps = document.querySelector('#scaffold-https').checked;
      const { sitePath, appUrl, previewUrl } = projectUrls(normProj(projectName), parent);

      const payload = {
        ...review.input,
        sourceRoot: info.sourceRoot,
        expectedDestination: review.confirmed,
        accessMode,
        sourceType,
        sourcePath: sourceType === 'git' ? '' : selectedSource(),
        gitUrl: sourceType === 'git' ? selectedSource() : '',
        speedMode: document.querySelector('#scaffold-speed-mode').value,
        phpRuntime: document.querySelector('#scaffold-php-runtime').value,
        https: useHttps,
        overwrite: document.querySelector('#scaffold-overwrite').checked,
        dbName,
        dbMode,
        sqlFile: document.querySelector('#scaffold-sql-path').value.trim(),
        cloneFromDb: dbMode === 'clone' ? document.querySelector('#scaffold-clone-db-select').value : '',
        envVars: {
          randomKey: document.querySelector('#scaffold-random-key').value.trim(),
          sitePath,
          appUrl,
          dbHost: document.querySelector('#scaffold-db-host').value.trim() || '127.0.0.1',
          dbPort: document.querySelector('#scaffold-db-port').value.trim() || '3306',
          dbDatabase: dbName
        }
      };

      const task = (label, field, enabled = true) => ({
        label, status: enabled && document.querySelector(field).checked ? 'pending' : 'skipped'
      });
      const tasks = {
        hosts: task('Đồng bộ hosts', '#scaffold-autosync', accessMode === 'vhost'),
        composer: task('Composer', '#scaffold-run-composer'),
        editor: task('Mở Editor', '#scaffold-open-editor-after'),
        web: task('Mở website', '#scaffold-open-web-after'),
        admin: task('Mở trang quản trị', '#scaffold-open-admin-after')
      };
      setWorking(true);
      document.querySelector('#scaffold-progress-bar').value = 0;
      document.querySelector('#scaffold-progress-label').textContent = 'Đang tạo dự án…';
      try {
        const res = await snekbox.mutate(() => window.api.scaffoldCreate(payload));
        if (!res?.result) return;
        completion = {
          result: res.result,
          sitePatch: res.sitePatch,
          url: res.result.sitePath ? new URL(res.result.sitePath, previewUrl).href : previewUrl,
          tasks: {
            site: { label: 'Cấu hình site, chứng chỉ và vhost', status: res.siteError ? 'error' : 'done', detail: res.siteError },
            ...tasks
          }
        };
        updateStepUi();
        if (!res.siteError) await completeScaffold();
      } finally {
        setWorking(false);
        if (completion) renderCompletion();
      }
    });

    window.api.onScaffoldProgress?.(p => {
      const box = document.querySelector('#scaffold-progress-box');
      const bar = document.querySelector('#scaffold-progress-bar');
      const lbl = document.querySelector('#scaffold-progress-label');
      if (box && !box.hidden) {
        lbl.textContent = p.label || 'Đang xử lý…';
        bar.value = Number(p.percent || 0);
      }
    });
  }

  snekbox.modules.scaffold = { init, open };
})();
