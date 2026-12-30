(() => {
  const snekbox = window.SnekBox;
  let profiles = [];
  let quickMode = 'changed';
  let currentRemoteDir = '/public_html';
  let createKind = '';
  let activePreviewId = '';

  const RESULT_STATUS = {
    ok: ['Thành công', 'running'],
    success: ['Thành công', 'running'],
    no_changes: ['Không có thay đổi', 'installed'],
    partial: ['Hoàn tất một phần', 'warning'],
    failed: ['Thất bại', 'danger'],
    cancelled: ['Đã hủy', 'warning'],
    needs_review: ['Cần đối chiếu trên host', 'danger']
  };

  const STEP_LABELS = {
    export_db: 'Xuất & chuẩn hóa SQL',
    scan: 'Quét danh sách file',
    connect: 'Kết nối hosting',
    conflict_check: 'Kiểm tra xung đột nội dung',
    backup_remote: 'Sao lưu bản gốc trên host',
    upload: 'Tải mã nguồn lên host',
    baseline: 'Lưu mốc nội dung deploy',
    manifest: 'Cập nhật manifest',
    import_db: 'Nhập SQL lên host',
    upload_sql: 'Tải file SQL lên host',
    clear_cache: 'Xóa cache trên host',
    verify_url: 'Kiểm tra URL sau deploy',
    error: 'Gặp lỗi'
  };

  const CONFLICT_LABELS = {
    remote_modified: { text: 'Host đã sửa', cls: 'status--warning' },
    remote_deleted: { text: 'Host đã xóa', cls: 'status--danger' },
    no_baseline: { text: 'Chưa có mốc', cls: 'status--warning' },
    unreadable: { text: 'Không đọc được', cls: 'status--danger' },
    unknown: { text: 'Không rõ trạng thái', cls: 'status--danger' },
    safe_update: { text: 'Cập nhật an toàn', cls: 'status--running' },
    new_file: { text: 'File mới', cls: 'status--installed' },
    same_as_remote: { text: 'Giống hệt host', cls: 'status--installed' }
  };

  function setNotice(msg = '', isError = false) {
    const el = document.querySelector('#deploy-notice');
    if (!el) return;
    el.textContent = msg;
    el.hidden = !msg;
    el.classList.toggle('notice--error', Boolean(isError));
  }

  function readFtp() {
    return {
      id: document.querySelector('#deploy-profile-select')?.value || '',
      name: document.querySelector('#deploy-profile-name')?.value.trim() || '',
      environment: document.querySelector('#deploy-environment')?.value || 'demo',
      protocol: document.querySelector('#deploy-protocol')?.value || 'ftp',
      host: document.querySelector('#deploy-host')?.value.trim() || '',
      port: Number(document.querySelector('#deploy-port')?.value) || 0,
      user: document.querySelector('#deploy-user')?.value.trim() || '',
      password: document.querySelector('#deploy-pass')?.value || '',
      remotePath: document.querySelector('#deploy-remote-path')?.value.trim() || '/public_html',
      demoUrl: document.querySelector('#deploy-demo-url')?.value.trim() || ''
    };
  }

  function updatePortHint() {
    document.querySelector('#deploy-port').placeholder =
      document.querySelector('#deploy-protocol').value === 'sftp' ? '22' : '21';
  }

  function readDb() {
    const pwd = document.querySelector('#deploy-db-pass')?.value || '';
    return {
      host: document.querySelector('#deploy-db-host')?.value.trim() || 'localhost',
      port: Number(document.querySelector('#deploy-db-port')?.value) || 3306,
      name: document.querySelector('#deploy-db-name')?.value.trim() || '',
      user: document.querySelector('#deploy-db-user')?.value.trim() || '',
      pass: pwd,
      password: pwd
    };
  }

  function readOptions() {
    return {
      quickMode,
      includeVendor: document.querySelector('#deploy-include-vendor').checked,
      incremental: document.querySelector('#deploy-incremental').checked,
      skipThumbsCache: document.querySelector('#deploy-skip-thumbs').checked,
      excludePatterns: document.querySelector('#deploy-excludes').value.split(/\r?\n/).map(line => line.trim()).filter(Boolean),
      importMode: document.querySelector('#deploy-import-mode').value || 'auto',
      localDbName: document.querySelector('#deploy-local-db').value || ''
    };
  }

  function fillProfile(p) {
    if (!p) return;
    document.querySelector('#deploy-profile-name').value = p.name || '';
    document.querySelector('#deploy-environment').value = p.environment || 'demo';
    document.querySelector('#deploy-protocol').value = p.protocol || 'ftp';
    document.querySelector('#deploy-host').value = p.host || '';
    document.querySelector('#deploy-port').value = p.port || '';
    updatePortHint();
    document.querySelector('#deploy-user').value = p.user || '';
    document.querySelector('#deploy-pass').value = '';
    document.querySelector('#deploy-pass').placeholder = p.requiresPasswordReentry ? 'Nhập lại mật khẩu FTP/SFTP' : 'Nhập để ghi đè mật khẩu đã lưu';
    document.querySelector('#deploy-remote-path').value = p.remotePath || '/public_html';
    document.querySelector('#deploy-demo-url').value = p.demoUrl || '';
    document.querySelector('#deploy-db-host').value = p.remoteDbHost || 'localhost';
    document.querySelector('#deploy-db-port').value = p.remoteDbPort || 3306;
    document.querySelector('#deploy-db-name').value = p.remoteDbName || '';
    document.querySelector('#deploy-db-user').value = p.remoteDbUser || '';
    document.querySelector('#deploy-db-pass').value = '';
    document.querySelector('#deploy-db-pass').placeholder = p.requiresDbPasswordReentry ? 'Nhập lại mật khẩu DB' : 'Nhập để ghi đè mật khẩu đã lưu';
    document.querySelector('#deploy-import-mode').value = p.importMode || 'auto';
  }

  function renderProfiles(selectedId = '') {
    const sel = document.querySelector('#deploy-profile-select');
    if (!sel) return;
    sel.replaceChildren(
      Object.assign(snekbox.makeEl('option', 'field__option', '-- Hồ sơ mới --'), { value: '' }),
      ...profiles.map(p => Object.assign(snekbox.makeEl('option', 'field__option', `${p.name} [${(p.environment || 'demo').toUpperCase()}]`), { value: p.id }))
    );
    if (selectedId && profiles.some(p => p.id === selectedId)) sel.value = selectedId;
  }

  function renderSteps(steps = []) {
    const wrap = document.querySelector('#deploy-steps-list');
    if (!wrap) return;
    wrap.replaceChildren(...steps.map(st => {
      const cls = st.status === 'ok'
        ? 'step-timeline__item--ok'
        : st.status === 'warn'
          ? 'step-timeline__item--warn'
          : st.status === 'skipped'
            ? ''
            : 'step-timeline__item--error';
      const row = snekbox.makeEl('div', cls ? `step-timeline__item ${cls}` : 'step-timeline__item');
      row.append(
        snekbox.makeEl('span', 'step-timeline__name', STEP_LABELS[st.id] || st.id),
        snekbox.makeEl('span', 'step-timeline__detail', st.detail || st.status)
      );
      return row;
    }));
  }

  function sessionConnection(target) {
    const current = readFtp();
    if (!target?.user) return current;
    const matchesAccount = config => {
      const port = Number(config.port) || (config.protocol === 'sftp' ? 22 : 21);
      return config.protocol === target.protocol && config.host.trim().toLowerCase() === target.host
        && port === target.port && config.user === target.user;
    };
    const matchesCurrent = matchesAccount(current);
    const saved = profiles.find(profile => profile.id === current.id && matchesAccount(profile))
      || profiles.find(matchesAccount);
    return {
      id: saved?.id || '',
      protocol: target.protocol,
      host: target.host,
      port: target.port,
      user: target.user,
      remotePath: target.remoteBase,
      environment: target.environment,
      password: matchesCurrent ? current.password : '',
      demoUrl: matchesCurrent ? current.demoUrl : ''
    };
  }

  function openRollbackModal(deployId, target) {
    return openSessionReview(deployId, target, false);
  }

  async function openSessionReview(deployId, target, reconcile) {
    if (activePreviewId) return;
    const ftp = sessionConnection(target);
    const action = reconcile ? window.api.deployReconcile : window.api.deployRollbackPreview;
    const result = await snekbox.invokeData(() => action({ deployId, ftpConfig: !reconcile && target && !target.user ? null : ftp }));
    if (!result) return;
    if (reconcile) refreshHistory();

    const dialog = document.querySelector('#deploy-rollback-dialog');
    const savedTarget = result.target || result;
    document.querySelector('#deploy-rollback-title').textContent = reconcile ? 'Đối chiếu phiên deploy' : 'Xem trước khôi phục tệp';
    document.querySelector('#deploy-rollback-meta').replaceChildren(
      ...[
        ['Phiên', result.deployId],
        ['Host', savedTarget.port ? savedTarget.protocol.toUpperCase() + ' ' + savedTarget.host + ':' + savedTarget.port : savedTarget.host],
        ['Tài khoản', savedTarget.user],
        ['Môi trường', savedTarget.environment],
        ['Thư mục đích', savedTarget.remoteBase]
      ].filter(([, value]) => value).map(([label, value]) => {
        const row = snekbox.makeEl('div', 'check-row');
        row.append(snekbox.makeEl('span', 'job-row__meta', label), snekbox.makeEl('strong', 'job-row__title', value));
        return row;
      })
    );

    const notes = [...(result.blockers || [])];
    if (result.backupDir) notes.push('Bản sao cục bộ ' + result.backupDir);
    if (!reconcile) notes.push('Khôi phục áp dụng cho tệp. Dữ liệu DB được giữ nguyên.');
    const notesEl = document.querySelector('#deploy-rollback-blockers');
    notesEl.hidden = notes.length === 0;
    notesEl.replaceChildren(...notes.map(note => snekbox.makeEl('p', 'notice', note)));

    const candidates = reconcile ? result.retryFiles || [] : result.filesToRestore || [];
    const remaining = reconcile ? result.items || [] : result.retainedFiles || [];
    const selections = new Map();
    document.querySelector('#deploy-rollback-restore-heading').textContent = reconcile ? 'Tệp có thể thử lại' : 'Tệp có thể khôi phục';
    document.querySelector('#deploy-rollback-restore-list').replaceChildren(...candidates.map(file => {
      const label = snekbox.makeEl('label', 'check-item');
      const checkbox = snekbox.makeEl('input', 'check-item__input');
      checkbox.type = 'checkbox';
      checkbox.checked = true;
      selections.set(file.relPath, checkbox);
      label.append(checkbox, snekbox.makeEl('span', 'check-item__label', file.relPath + ' (' + snekbox.formatBytes(file.size) + ')'));
      return label;
    }));
    document.querySelector('#deploy-rollback-restore-count').textContent = String(candidates.length);
    document.querySelector('#deploy-rollback-new-heading').textContent = reconcile ? 'Kết quả trên host' : 'Tệp được giữ lại';
    document.querySelector('#deploy-rollback-new-count').textContent = String(remaining.length);
    document.querySelector('#deploy-rollback-new-list').textContent = remaining
      .map(file => file.relPath + ' · ' + file.reason).join('\n') || 'Không có tệp trong danh sách.';

    const submit = document.querySelector('#deploy-rollback-submit');
    submit.textContent = reconcile ? 'Thử lại tệp đã chọn' : 'Khôi phục tệp đã chọn';
    const updateSubmit = () => {
      submit.disabled = !result.previewId || !Array.from(selections.values()).some(input => input.checked);
    };
    for (const checkbox of selections.values()) checkbox.onchange = updateSubmit;
    updateSubmit();

    const close = () => dialog.close();
    document.querySelector('#deploy-rollback-close').onclick = close;
    document.querySelector('#deploy-rollback-cancel').onclick = close;
    document.querySelector('#deploy-rollback-form').onsubmit = async event => {
      event.preventDefault();
      if (submit.disabled || activePreviewId) return;
      const skipFiles = Array.from(selections.entries()).filter(([, input]) => !input.checked).map(([path]) => path);
      close();
      switchDeployTab('run');
      await runConfirmedDeploy(result.projectDir, ftp, { previewId: result.previewId, skipFiles, overwriteFiles: [] }, !reconcile);
    };
    dialog.showModal();
  }

  async function refreshHistory() {
    const list = document.querySelector('#deploy-history-list');
    if (!list) return;
    const res = await window.api.deployHistory().catch(() => null);
    const items = res?.ok ? res.data : [];
    if (!items.length) {
      const li = snekbox.makeEl('li', 'activity-item');
      li.append(snekbox.makeEl('span', 'activity-item__meta', 'Chưa có lịch sử deploy nào.'));
      list.replaceChildren(li);
      return;
    }
    list.replaceChildren(...items.map(it => {
      const li = snekbox.makeEl('li', 'activity-item');
      const body = snekbox.makeEl('div', 'activity-item__body');
      const [statusTxt, statusCls] = RESULT_STATUS[it.status] || RESULT_STATUS.failed;
      const title = snekbox.makeEl('strong', 'activity-item__title', `${it.project || 'Deploy'} → ${it.profileName || it.host || '—'} [${(it.target?.environment || it.environment || 'demo').toUpperCase()}]`);
      const targetInfo = it.host ? ` · ${it.host}${it.remoteBase || ''}` : '';
      const meta = snekbox.makeEl('span', 'activity-item__meta', `${it.uploadedCount ?? it.uploadedFiles ?? 0} tệp${it.operation === 'rollback' ? ' · Khôi phục' : ''}${it.dbSynced ? ' · DB' : ''}${targetInfo} · ${(it.durationMs / 1000).toFixed(1)}s`);
      body.append(title, meta);
      if (it.detail) {
        body.append(snekbox.makeEl('span', 'sched-error-text', it.detail));
      }
      const right = snekbox.makeEl('div', 'history-row__actions');
      right.append(snekbox.makeEl('span', `status status--${statusCls}`, statusTxt));
      if (it.steps?.length || it.failedFiles?.length || it.backupDir) {
        right.append(snekbox.button('Chi tiết', () => {
          snekbox.modal.openDetailReport({
            title: `Lịch sử deploy: ${it.deployId || it.id}`,
            rows: [
              { label: 'Dự án', value: it.project },
              { label: 'Host', value: it.host || it.profileName || '—' },
              { label: 'Thư mục đích', value: it.remoteBase || '—' },
              { label: 'Trạng thái', value: statusTxt }
            ],
            logText: [
              'CÁC BƯỚC THỰC HIỆN:',
              ...(it.steps || []).map(s => `[${s.status.toUpperCase()}] ${STEP_LABELS[s.id] || s.id}: ${s.detail}`),
              ...(it.changedFiles?.length ? ['\nFILE ĐÃ TÁC ĐỘNG:', ...it.changedFiles.map(f => `- ${f}`)] : []),
              ...(it.failedFiles?.length ? ['\nFILE LỖI:', ...it.failedFiles.map(f => `- ${f.relPath || f.stage}: ${f.message || f.error}`)] : [])
            ].join('\n')
          });
        }, false, 'quiet'));
      }
      if (it.canReconcile) {
        right.append(snekbox.button('Đối chiếu host', () => openSessionReview(it.deployId, it.target, true), false, 'quiet'));
      }
      if (it.backupReady || it.canReconcile) {
        right.append(snekbox.button('Xem khôi phục', () => openRollbackModal(it.deployId || it.id, it.target || {}), false, 'compact'));
      }
      right.append(snekbox.makeEl('span', 'activity-item__time', snekbox.timeAgo(it.at)));
      li.append(body, right);
      return li;
    }));
  }

  function switchDeployTab(tab) {
    const active = ['run', 'remote', 'history'].includes(tab) ? tab : 'run';
    document.querySelectorAll('[data-dp-tab]').forEach(btn => {
      const match = btn.dataset.dpTab === active;
      btn.classList.toggle('sub-tab--active', match);
      btn.setAttribute('aria-selected', String(match));
    });
    ['run', 'remote', 'history'].forEach(key => {
      const pane = document.querySelector(`#dp-pane-${key}`);
      if (pane) pane.hidden = key !== active;
    });
    if (active === 'history' && snekbox.state.current?.vipActive) refreshHistory();
    if (active === 'remote' && snekbox.state.current?.vipActive) {
      const ftp = readFtp();
      if (ftp.host && ftp.user) loadRemote(currentRemoteDir || ftp.remotePath || '/public_html');
    }
  }

  async function initView() {
    const vipActive = Boolean(snekbox.state.current?.vipActive);
    const gate = document.querySelector('#deploy-vip-gate');
    const workspace = document.querySelector('#deploy-workspace');
    if (gate) gate.hidden = vipActive;
    if (workspace) workspace.hidden = !vipActive;
    const actions = document.querySelector('#deploy-header-actions');
    if (actions) {
      actions.querySelectorAll('button').forEach(btn => { btn.disabled = !vipActive; });
    }
    if (!vipActive) return;
    const sites = snekbox.state.current?.sites || [];
    const siteSel = document.querySelector('#deploy-site-select');
    const prev = siteSel.value;
    if (!sites.length) {
      siteSel.replaceChildren(Object.assign(snekbox.makeEl('option', 'field__option', '-- Chưa có dự án --'), { value: '' }));
      document.querySelector('#deploy-project-path').value = '';
      document.querySelector('#deploy-env-badge').textContent = 'Chưa chọn';
    } else {
      siteSel.replaceChildren(...sites.map(s => Object.assign(snekbox.makeEl('option', 'field__option', s.name), { value: s.directory })));
      if (sites.some(s => s.directory === prev)) siteSel.value = prev;
      if (siteSel.value) {
        document.querySelector('#deploy-project-path').value = siteSel.value;
        document.querySelector('#deploy-env-badge').textContent = siteSel.options[siteSel.selectedIndex]?.textContent || 'Đã chọn';
      }
    }
    const dbRes = await window.api.databases().catch(() => null);
    const dbSel = document.querySelector('#deploy-local-db');
    const dbs = dbRes?.ok ? dbRes.data : [];
    dbSel.replaceChildren(
      Object.assign(snekbox.makeEl('option', 'field__option', '-- Không chọn DB --'), { value: '' }),
      ...dbs.map(d => Object.assign(snekbox.makeEl('option', 'field__option', d), { value: d }))
    );
    const profRes = await window.api.deployProfilesList().catch(() => null);
    if (profRes?.ok) {
      profiles = profRes.data || [];
      renderProfiles();
    }
    refreshHistory();
  }

  function openForSite(siteName) {
    snekbox.showView('deploy');
    const site = (snekbox.state.current?.sites || []).find(s => s.name === siteName);
    if (site) {
      setTimeout(() => {
        const sel = document.querySelector('#deploy-site-select');
        if (sel) sel.value = site.directory;
        document.querySelector('#deploy-project-path').value = site.directory;
        if (site.dbName) document.querySelector('#deploy-local-db').value = site.dbName;
      }, 80);
    }
  }

  async function loadRemote(targetDir) {
    currentRemoteDir = targetDir || '/';
    document.querySelector('#deploy-remote-cwd').value = currentRemoteDir;
    const res = await snekbox.invokeData(() => window.api.deployRemoteList(readFtp(), currentRemoteDir));
    if (!res) return;
    const tbody = document.querySelector('#deploy-remote-tbody');
    tbody.replaceChildren(...(res.entries || []).map(e => {
      const tr = snekbox.makeEl('tr', 'data-table__row');
      const nameCell = snekbox.makeEl('td', 'data-table__cell');
      if (e.isDirectory) {
        const btn = snekbox.makeEl('button', 'item-name__link', `📁 ${e.name}`);
        btn.type = 'button';
        btn.addEventListener('click', () => loadRemote((currentRemoteDir === '/' ? '' : currentRemoteDir) + '/' + e.name));
        nameCell.append(btn);
      } else {
        nameCell.textContent = e.name;
      }
      tr.append(
        nameCell,
        snekbox.makeEl('td', 'data-table__cell', e.isDirectory ? '—' : snekbox.formatBytes(e.size)),
        snekbox.makeEl('td', 'data-table__cell', e.modified || e.date || '—'),
        snekbox.makeEl('td', 'data-table__cell')
      );
      tr.lastChild.append(snekbox.button('Xóa', () => {
        const ftp = readFtp();
        const parent = targetDir || '/';
        const path = (parent === '/' ? '' : parent) + '/' + e.name;
        snekbox.modal.confirmAction({
          title: 'Xóa trên host',
          description: `${ftp.host} · ${path}`,
          confirmLabel: 'Xóa',
          danger: true,
          onConfirm: async () => {
            const ok = await snekbox.invokeData(() => window.api.deployRemoteDelete(ftp, path, e.isDirectory));
            if (ok && currentRemoteDir === parent) loadRemote(parent);
          }
        });
      }, false, 'quiet'));
      return tr;
    }));
  }

  function renderLiveInspection(res) {
    const box = document.querySelector('#deploy-live-box');
    if (!box || !res) return;
    box.hidden = false;
    const target = res.target;
    document.querySelector('#deploy-live-target-badge').textContent = `${target.protocol.toUpperCase()} · ${target.host}:${target.port} ${target.remoteBase}`;
    document.querySelector('#deploy-live-summary').replaceChildren(
      snekbox.makeEl('span', 'status status--running', `Sẵn sàng gửi: ${res.summary.upload}`),
      snekbox.makeEl('span', 'status status--warning', `Cần quyết định: ${res.summary.requiresDecision}`),
      snekbox.makeEl('span', 'status status--danger', `Bị chặn: ${res.summary.blocked}`)
    );
    document.querySelector('#deploy-live-log').textContent = res.items
      .slice(0, 60).map(file => `${file.relPath} · ${file.reason}`).join('\n');
  }

  function renderConflictDiff(diff, relPath) {
    const panel = document.querySelector('#deploy-diff-panel');
    const titleEl = document.querySelector('#deploy-diff-title');
    const noticeEl = document.querySelector('#deploy-diff-notice');
    const bodyEl = document.querySelector('#deploy-diff-body');
    if (!panel || !bodyEl) return;
    panel.hidden = false;
    titleEl.textContent = `Khác biệt: ${relPath}`;
    noticeEl.hidden = false;
    noticeEl.textContent = diff?.found ? 'Nội dung đã qua bộ lọc thông tin nhạy cảm.' : 'Bản xem khác biệt đã hết hạn hoặc không khả dụng.';
    bodyEl.replaceChildren();
    if (diff?.found) {
      bodyEl.append(
        snekbox.makeEl('strong', 'diff-line__text', 'Nội dung trên host'),
        snekbox.makeEl('pre', 'diff-line__text', diff.remote),
        snekbox.makeEl('strong', 'diff-line__text', 'Nội dung local'),
        snekbox.makeEl('pre', 'diff-line__text', diff.local)
      );
    }
  }

  async function openDeployConfirmModal({ projectDir, ftp, options, previewOnly = false }) {
    setNotice('Đang đối chiếu nội dung local, host và mốc lần deploy gần nhất…');
    const report = await snekbox.invokeData(() => window.api.deployInspectConflicts({
      projectDir,
      profileId: document.querySelector('#deploy-profile-select').value,
      ftpConfig: ftp,
      options
    }));
    setNotice('');
    if (!report?.target) return;

    const dialog = document.querySelector('#deploy-confirm-dialog');
    const sum = report.summary || {};
    document.querySelector('#deploy-confirm-title').textContent = previewOnly
      ? 'Xem trước & kiểm tra xung đột trước khi deploy'
      : 'Xác nhận triển khai lên Hosting';

    document.querySelector('#deploy-confirm-meta').replaceChildren(
      ...[
        { label: 'Host', value: `${report.target.protocol.toUpperCase()} ${report.target.host}:${report.target.port}` },
        { label: 'Môi trường', value: (report.target.environment || 'demo').toUpperCase() },
        { label: 'Thư mục đích', value: report.target.remoteBase },
        { label: 'Chế độ', value: document.querySelector(`[data-quick-mode="${options.quickMode}"]`)?.textContent || options.quickMode },
        { label: 'Loại trừ', value: options.excludePatterns.join(', ') || 'Không có mẫu loại trừ bổ sung' },
        { label: 'Tùy chọn', value: [options.incremental && 'Chỉ phần thay đổi', options.includeVendor ? 'Có vendor' : 'Bỏ vendor', options.skipThumbsCache && 'Bỏ thumbs và cache'].filter(Boolean).join(' · ') },
        { label: 'Mốc so sánh', value: report.hasBaseline ? 'Đã có mốc cho môi trường này' : 'Chưa có mốc (lần đầu hoặc khác môi trường)' }
      ].map(row => {
        const div = snekbox.makeEl('div', 'check-row');
        div.append(snekbox.makeEl('span', 'job-row__meta', row.label), snekbox.makeEl('strong', 'job-row__title', row.value));
        return div;
      })
    );

    document.querySelector('#deploy-conflict-summary').replaceChildren(
      snekbox.makeEl('span', 'status status--running', `Sẽ gửi: ${sum.upload || 0}`),
      snekbox.makeEl('span', 'status status--installed', `Giống host (bỏ qua): ${sum.sameAsRemote || 0}`),
      snekbox.makeEl('span', `status ${(sum.requiresDecision || 0) > 0 ? 'status--warning' : 'status--installed'}`, `Cần xử lý: ${sum.requiresDecision || 0}`),
      snekbox.makeEl('span', `status ${(sum.blocked || 0) > 0 ? 'status--danger' : 'status--installed'}`, `Bị chặn: ${sum.blocked || 0}`)
    );

    const diffPanel = document.querySelector('#deploy-diff-panel');
    diffPanel.hidden = true;
    document.querySelector('#deploy-diff-close').onclick = () => { diffPanel.hidden = true; };

    const decisionSelects = new Map();
    const conflictItems = (report.items || []).filter(i => i.requiresDecision);
    const conflictPanel = document.querySelector('#deploy-conflict-panel');
    const conflictList = document.querySelector('#deploy-conflict-list');
    document.querySelector('#deploy-conflict-count').textContent = String(conflictItems.length);
    conflictPanel.hidden = conflictItems.length === 0;
    conflictList.replaceChildren(...conflictItems.map(item => {
      const badgeSpec = CONFLICT_LABELS[item.status] || { text: item.status, cls: 'status--warning' };
      const row = snekbox.makeEl('div', `conflict-row ${item.status === 'remote_deleted' ? 'conflict-row--danger' : 'conflict-row--warn'}`);
      const info = snekbox.makeEl('div', 'conflict-row__info');
      const pathEl = snekbox.makeEl('strong', 'conflict-row__path', item.relPath);
      const reasonEl = snekbox.makeEl('span', 'conflict-row__reason', item.reason);
      const metaLine = snekbox.makeEl('span', 'conflict-row__reason', `Local: ${snekbox.formatBytes(item.localSize)} · Host: ${item.remoteExists ? snekbox.formatBytes(item.remoteSize) : 'Không tồn tại'}${item.transformed ? ' · Nội dung biến đổi khi gửi' : ''}`);
      info.append(snekbox.makeEl('span', `status ${badgeSpec.cls}`, badgeSpec.text), pathEl, reasonEl, metaLine);

      const controls = snekbox.makeEl('div', 'conflict-row__controls');
      if (item.isEnv) {
        controls.append(snekbox.makeEl('span', 'tag-badge', 'Ẩn nội dung .env'));
      } else if (item.canDiff) {
        controls.append(snekbox.button('Xem khác biệt', async () => {
          const diff = await snekbox.invokeData(() => window.api.deployConflictDiff(report.previewId, item.relPath));
          if (diff) renderConflictDiff(diff, item.relPath);
        }, false, 'quiet'));
      } else {
        controls.append(snekbox.makeEl('span', 'tag-badge', 'Không xem diff'));
      }

      const sel = snekbox.makeEl('select', 'field field--compact');
      sel.setAttribute('aria-label', `Chọn xử lý cho ${item.relPath}`);
      sel.append(
        Object.assign(snekbox.makeEl('option', 'field__option', 'Giữ nguyên host (Bỏ qua)'), { value: 'skip' }),
        Object.assign(snekbox.makeEl('option', 'field__option', 'Xác nhận ghi đè lên host'), { value: 'overwrite' })
      );
      sel.value = 'skip';
      decisionSelects.set(item.relPath, sel);
      controls.append(sel);
      row.append(info, controls);
      return row;
    }));

    const blockedItems = (report.items || []).filter(i => i.status === 'unreadable' || i.status === 'unknown');
    const blockedPanel = document.querySelector('#deploy-conflict-blocked-panel');
    const blockedList = document.querySelector('#deploy-conflict-blocked-list');
    document.querySelector('#deploy-conflict-blocked-count').textContent = String(blockedItems.length);
    blockedPanel.hidden = blockedItems.length === 0;
    blockedList.replaceChildren(...blockedItems.map(item => {
      const badgeSpec = CONFLICT_LABELS[item.status] || { text: 'Bị chặn', cls: 'status--danger' };
      const row = snekbox.makeEl('div', 'conflict-row conflict-row--danger');
      const info = snekbox.makeEl('div', 'conflict-row__info');
      info.append(
        snekbox.makeEl('span', `status ${badgeSpec.cls}`, badgeSpec.text),
        snekbox.makeEl('strong', 'conflict-row__path', item.relPath),
        snekbox.makeEl('span', 'conflict-row__reason', item.reason)
      );
      row.append(info);
      return row;
    }));

    const sendCheckboxes = new Map();
    const safeUpdates = (report.items || []).filter(i => i.status === 'safe_update');
    const newFiles = (report.items || []).filter(i => i.status === 'new_file');

    const buildSelectableCard = (title, list, emptyText) => {
      const card = snekbox.makeEl('div', 'panel');
      const head = snekbox.makeEl('header', 'panel__header');
      head.append(snekbox.makeEl('h3', 'panel__title', `${title} (${list.length})`));
      const body = snekbox.makeEl('div', 'panel-body');
      if (!list.length) {
        body.append(snekbox.makeEl('span', 'conflict-row__reason', emptyText));
      } else {
        const wrap = snekbox.makeEl('div', 'conflict-select-list');
        for (const item of list) {
          const lbl = snekbox.makeEl('label', 'conflict-select-item');
          const cb = document.createElement('input');
          cb.type = 'checkbox';
          cb.className = 'check-item__input';
          cb.checked = true;
          sendCheckboxes.set(item.relPath, cb);
          const txt = snekbox.makeEl('span', 'conflict-select-item__label', `${item.relPath} (${snekbox.formatBytes(item.localSize)})`);
          lbl.append(cb, txt);
          wrap.append(lbl);
        }
        body.append(wrap);
      }
      card.append(head, body);
      return card;
    };

    document.querySelector('#deploy-confirm-db-note').textContent = report.writeAllowed
      ? 'Tệp cũ được sao lưu trước khi thay thế. Danh sách xác nhận có hiệu lực 10 phút.'
      : options.quickMode === 'database'
        ? 'Dùng nút Xuất SQL để tạo bản sao cơ sở dữ liệu cục bộ.'
        : 'Chế độ xem trước. Deploy tệp hiện chỉ mở cho môi trường Demo.';

    document.querySelector('#deploy-confirm-lists').replaceChildren(
      buildSelectableCard('File mới', newFiles, 'Không có file mới.'),
      buildSelectableCard('Cập nhật an toàn', safeUpdates, 'Không có file cập nhật an toàn.')
    );

    const submitBtn = document.querySelector('#deploy-confirm-submit');
    submitBtn.disabled = options.quickMode === 'database' || !report.writeAllowed || report.scannedCount !== report.totalCount;
    submitBtn.textContent = previewOnly ? 'Triển khai theo lựa chọn' : 'Xác nhận Deploy';
    const close = () => dialog.close();
    document.querySelector('#deploy-confirm-close').onclick = close;
    document.querySelector('#deploy-confirm-cancel').onclick = close;
    document.querySelector('#deploy-confirm-form').onsubmit = async event => {
      event.preventDefault();
      if (submitBtn.disabled || activePreviewId) return;
      if (JSON.stringify(options) !== JSON.stringify(readOptions())
        || JSON.stringify(ftp) !== JSON.stringify(readFtp())
        || projectDir !== document.querySelector('#deploy-project-path').value) {
        close();
        setNotice('Lựa chọn Deploy đã đổi. Hãy kiểm tra lại danh sách tệp.', true);
        return;
      }
      const overwriteFiles = [];
      const skipFiles = [];
      for (const [rel, sel] of decisionSelects.entries()) {
        if (sel.value === 'overwrite') overwriteFiles.push(rel);
        else skipFiles.push(rel);
      }
      for (const [rel, cb] of sendCheckboxes.entries()) {
        if (!cb.checked) skipFiles.push(rel);
      }
      close();
      await runConfirmedDeploy(projectDir, ftp, {
        previewId: report.previewId,
        overwriteFiles,
        skipFiles
      });
    };
    dialog.showModal();
  }

  async function runConfirmedDeploy(projectDir, ftp, conflictDecisions, rollback = false) {
    const abortBtn = document.querySelector('#deploy-abort-btn');
    const prog = document.querySelector('#deploy-progress');
    const rollbackBtn = document.querySelector('#deploy-rollback-result-btn');
    activePreviewId = conflictDecisions.previewId;
    abortBtn.hidden = false;
    prog.hidden = false;
    document.querySelector('#deploy-progress-label').textContent = 'Đang bắt đầu deploy…';
    document.querySelector('#deploy-progress-bar').value = 0;
    const reconcileBtn = document.querySelector('#deploy-reconcile-result-btn');
    reconcileBtn.hidden = true;
    rollbackBtn.hidden = true;
    try {
      const run = rollback ? window.api.deployRollback : window.api.deployRun;
      const res = await snekbox.invokeData(() => run({
        projectDir,
        ftpConfig: ftp,
        conflictDecisions
      }));
      if (res) {
        document.querySelector('#deploy-result-panel').hidden = false;
        const badge = document.querySelector('#deploy-result-badge');
        const [statusText, statusClass] = RESULT_STATUS[res.status] || RESULT_STATUS.failed;
        badge.textContent = statusText;
        badge.className = `status status--${statusClass}`;
        renderSteps(res.steps || []);
        const lines = [
          `Phiên: ${res.deployId || '—'}`,
          `${res.operation === 'rollback' ? 'Tệp đã khôi phục' : 'Tệp đã tải lên'}: ${res.uploadedCount || 0}`,
          `Đã sao lưu trước ghi đè: ${res.overwrittenCount || 0} file · File mới: ${res.newCount || 0}`,
          `Thời gian: ${((res.durationMs || 0) / 1000).toFixed(1)}s`
        ];
        if (res.backupDir) lines.push(`Nhật ký và bản sao: ${res.backupDir}`);
        if (res.historyError) lines.push(`Lưu lịch sử thất bại: ${res.historyError}`);
        for (const file of res.failedFiles || []) lines.push(`${file.relPath || file.stage}: ${file.message}`);
        document.querySelector('#deploy-result-log').textContent = lines.join('\n');
        rollbackBtn.hidden = !res.backupReady;
        rollbackBtn.onclick = () => openRollbackModal(res.deployId, res.target);
        reconcileBtn.hidden = !res.backupDir || ['success', 'no_changes'].includes(res.status);
        reconcileBtn.onclick = () => openSessionReview(res.deployId, res.target, true);
        const demoUrl = ftp.demoUrl;
        const openBtn = document.querySelector('#deploy-open-demo');
        openBtn.hidden = !demoUrl;
        openBtn.onclick = () => snekbox.request(() => window.api.openUrl(demoUrl));
        snekbox.toast(statusText, { running: 'success', installed: 'info', warning: 'warning', danger: 'error' }[statusClass]);
        refreshHistory();
      } else {
        refreshHistory();
      }
    } finally {
      activePreviewId = '';
      abortBtn.hidden = true;
      prog.hidden = true;
    }
  }

  function init() {
    document.querySelector('#deploy-go-settings')?.addEventListener('click', () => {
      snekbox.showView('settings');
      snekbox.modules.settings?.openTab('license');
    });
    document.querySelectorAll('[data-dp-tab]').forEach(btn => {
      btn.addEventListener('click', () => switchDeployTab(btn.dataset.dpTab));
    });
    document.querySelectorAll('[data-quick-mode]').forEach(btn => {
      btn.addEventListener('click', () => {
        quickMode = btn.dataset.quickMode;
        document.querySelectorAll('[data-quick-mode]').forEach(b => b.classList.toggle('preset-chip--active', b === btn));
        document.querySelector('#deploy-incremental').checked = quickMode === 'changed';
      });
    });
    document.querySelector('#deploy-protocol')?.addEventListener('change', updatePortHint);
    document.querySelector('#deploy-site-select')?.addEventListener('change', event => {
      document.querySelector('#deploy-project-path').value = event.target.value;
    });
    document.querySelector('#deploy-pick-folder')?.addEventListener('click', async () => {
      const picked = await snekbox.invokeData(() => window.api.pickFolder());
      if (picked) document.querySelector('#deploy-project-path').value = picked.path;
    });
    document.querySelector('#deploy-profile-select')?.addEventListener('change', event => {
      const p = profiles.find(item => item.id === event.target.value);
      if (p) fillProfile(p);
    });
    document.querySelector('#deploy-profile-save')?.addEventListener('click', async () => {
      const ftp = readFtp();
      const db = readDb();
      const saved = await snekbox.invokeData(() => window.api.deployProfilesSave({
        ...ftp,
        remoteDbHost: db.host,
        remoteDbPort: db.port,
        remoteDbName: db.name,
        remoteDbUser: db.user,
        remoteDbPass: db.pass,
        importMode: document.querySelector('#deploy-import-mode').value
      }));
      if (saved) {
        const list = await window.api.deployProfilesList();
        if (list?.ok) profiles = list.data || [];
        renderProfiles(saved.id);
        fillProfile(saved);
        snekbox.toast(`Đã lưu hồ sơ "${saved.name}".`, 'success');
      }
    });
    document.querySelector('#deploy-profile-delete')?.addEventListener('click', async () => {
      const id = document.querySelector('#deploy-profile-select').value;
      if (!id) return;
      const res = await snekbox.invokeData(() => window.api.deployProfilesRemove(id));
      if (res) { profiles = res; renderProfiles(''); snekbox.toast('Đã xóa hồ sơ.', 'success'); }
    });
    document.querySelector('#deploy-precheck-btn')?.addEventListener('click', async () => {
      const projectDir = document.querySelector('#deploy-project-path').value;
      const res = await snekbox.invokeData(() => window.api.deployPrecheck({
        projectDir,
        profileId: document.querySelector('#deploy-profile-select').value,
        ftpConfig: readFtp(),
        options: readOptions()
      }));
      const box = document.querySelector('#deploy-precheck-box');
      if (!res || !box) return;
      box.hidden = false;
      box.replaceChildren(...res.checks.map(c => {
        const row = snekbox.makeEl('div', `validator-item validator-item--${c.ok ? 'ok' : 'error'}`);
        row.append(snekbox.makeEl('strong', 'validator-item__title', c.label));
        return row;
      }));
    });
    document.querySelector('#deploy-compare-btn')?.addEventListener('click', async () => {
      const projectDir = document.querySelector('#deploy-project-path').value;
      const res = await snekbox.invokeData(() => window.api.deployCompare({
        projectDir,
        profileId: document.querySelector('#deploy-profile-select').value,
        ftpConfig: readFtp(),
        options: readOptions()
      }));
      const box = document.querySelector('#deploy-manifest-box');
      if (!res || !box) return;
      box.hidden = false;
      document.querySelector('#deploy-manifest-log').textContent = [
        res.hasManifest ? 'Nguồn: Manifest lần deploy trước (chưa kiểm tra trực tiếp trên host)' : 'Chưa có manifest trước đó — tất cả file được tính là mới theo local.',
        `• Mới: ${res.newCount} · Thay đổi (ghi đè): ${res.changedCount} · Không đổi: ${res.unchangedCount}`,
        '',
        ...res.changedFiles.slice(0, 20).map(path => `[ĐỔI] ${path}`),
        ...res.newFiles.slice(0, 20).map(path => `[MỚI] ${path}`)
      ].join('\n');
    });
    document.querySelector('#deploy-compare-live-btn')?.addEventListener('click', async () => {
      const projectDir = document.querySelector('#deploy-project-path').value;
      if (!projectDir) { setNotice('Vui lòng chọn dự án.', true); return; }
      setNotice('Đang kiểm tra trực tiếp trên hosting…');
      const res = await snekbox.invokeData(() => window.api.deployCompareLive({
        projectDir,
        profileId: document.querySelector('#deploy-profile-select').value,
        ftpConfig: readFtp(),
        options: readOptions(),
        quickMode
      }));
      setNotice('');
      if (res) renderLiveInspection(res);
    });
    document.querySelector('#deploy-preview-btn')?.addEventListener('click', async () => {
      const projectDir = document.querySelector('#deploy-project-path').value;
      const ftp = readFtp();
      const opts = readOptions();
      if (projectDir && ftp.host && ftp.user) {
        await openDeployConfirmModal({ projectDir, ftp, options: opts, previewOnly: true });
        return;
      }
      const res = await snekbox.invokeData(() => window.api.deployPreview({
        projectDir,
        profileId: document.querySelector('#deploy-profile-select').value,
        ftpConfig: ftp,
        options: opts
      }));
      const box = document.querySelector('#deploy-preview-box');
      if (!res || !box) return;
      box.hidden = false;
      box.textContent = `Xem trước cục bộ (chưa kết nối host): ${res.fileCount || 0} file (${snekbox.formatBytes(res.totalBytes || 0)}).\n`
        + (res.files || []).slice(0, 40).map(f => f.path || f.relPath || f).join('\n');
    });
    document.querySelector('#deploy-test-btn')?.addEventListener('click', async () => {
      setNotice('Đang kiểm tra kết nối…');
      const res = await snekbox.invokeData(() => window.api.deployTest(readFtp()));
      if (res) setNotice(`Kết nối thành công! Thư mục: ${res.remotePath || '/'}`, false);
    });
    document.querySelector('#deploy-scan-domains-btn')?.addEventListener('click', async () => {
      const domains = await snekbox.invokeData(() => window.api.deployRemoteScanDomains(readFtp()));
      const chips = document.querySelector('#deploy-domain-chips');
      if (!chips || !domains) return;
      if (!domains.length) {
        chips.hidden = true;
        snekbox.toast('Không tìm thấy domain nào trên host.', 'info');
        return;
      }
      chips.hidden = false;
      chips.replaceChildren(...domains.map(d => {
        const btn = snekbox.makeEl('button', 'preset-chip', d);
        btn.type = 'button';
        btn.addEventListener('click', () => loadRemote(d));
        return btn;
      }));
    });
    document.querySelector('#deploy-remote-up')?.addEventListener('click', () => {
      const parts = currentRemoteDir.split('/').filter(Boolean);
      parts.pop();
      loadRemote('/' + parts.join('/'));
    });
    document.querySelector('#deploy-remote-pub')?.addEventListener('click', () => loadRemote('/public_html'));
    document.querySelector('#deploy-remote-refresh')?.addEventListener('click', () => loadRemote(currentRemoteDir));
    document.querySelector('#deploy-remote-go')?.addEventListener('click', () => loadRemote(document.querySelector('#deploy-remote-cwd').value));
    document.querySelector('#deploy-remote-use-cwd')?.addEventListener('click', () => {
      document.querySelector('#deploy-remote-path').value = currentRemoteDir;
      snekbox.toast(`Đã chọn ${currentRemoteDir}.`, 'success');
    });
    document.querySelector('#deploy-remote-mkdir-btn')?.addEventListener('click', () => { createKind = 'dir'; document.querySelector('#deploy-remote-create-box').hidden = false; });
    document.querySelector('#deploy-remote-mkfile-btn')?.addEventListener('click', () => { createKind = 'file'; document.querySelector('#deploy-remote-create-box').hidden = false; });
    document.querySelector('#deploy-remote-create-cancel')?.addEventListener('click', () => { document.querySelector('#deploy-remote-create-box').hidden = true; });
    document.querySelector('#deploy-remote-create-confirm')?.addEventListener('click', async () => {
      const name = document.querySelector('#deploy-remote-create-name').value.trim();
      if (!name) return;
      if (createKind === 'dir') await snekbox.invokeData(() => window.api.deployRemoteMkdir(readFtp(), currentRemoteDir, name));
      else await snekbox.invokeData(() => window.api.deployRemoteMkfile(readFtp(), currentRemoteDir, name, ''));
      document.querySelector('#deploy-remote-create-box').hidden = true;
      loadRemote(currentRemoteDir);
    });
    document.querySelector('#deploy-abort-btn')?.addEventListener('click', () => activePreviewId && window.api.deployAbort(activePreviewId));
    document.querySelector('#deploy-run-btn')?.addEventListener('click', async () => {
      const projectDir = document.querySelector('#deploy-project-path').value;
      const ftp = readFtp();
      const options = readOptions();
      if (options.quickMode === 'database') {
        document.querySelector('#deploy-sync-db-btn').focus();
        setNotice('Chọn Xuất SQL để lưu cơ sở dữ liệu cục bộ.');
        return;
      }
      if (!projectDir) { setNotice('Vui lòng chọn dự án cần deploy.', true); return; }
      if (!ftp.host || !ftp.user) { setNotice('Vui lòng nhập Host và User trước khi deploy.', true); return; }
      await openDeployConfirmModal({ projectDir, ftp, options });
    });
    document.querySelector('#deploy-sync-db-btn')?.addEventListener('click', async () => {
      const res = await snekbox.invokeData(() => window.api.deploySyncDb({ options: readOptions() }));
      if (res) setNotice(`Đã xuất SQL: ${res.exportedSqlFile}`);
    });
    document.querySelector('#deploy-verify-url-btn')?.addEventListener('click', async () => {
      const url = readFtp().demoUrl;
      if (!url) { snekbox.toast('Nhập URL Demo trước.', 'warning'); return; }
      const res = await snekbox.invokeData(() => window.api.deployVerifyUrl(url));
      if (res?.ok) snekbox.toast(`Website phản hồi OK (HTTP ${res.status} · ${res.latencyMs}ms).`, 'success');
      else snekbox.toast(`Website lỗi: ${res?.error || (res?.hasFatal ? 'Có PHP Fatal Error' : 'HTTP ' + res?.status)}`, 'error');
    });
    document.querySelector('#deploy-history-refresh')?.addEventListener('click', refreshHistory);
    document.querySelector('#deploy-backups-clear')?.addEventListener('click', () => {
      snekbox.modal.confirmAction({
        title: 'Dọn bản sao Deploy',
        description: 'Xóa toàn bộ các bản sao lưu file gốc trong data/deploy-backups/ để giải phóng dung lượng ổ đĩa?',
        confirmLabel: 'Dọn ngay',
        danger: true,
        onConfirm: async () => {
          const res = await snekbox.invokeData(() => window.api.deployBackupsClear());
          if (res) {
            snekbox.toast(`Đã dọn ${res.removedCount} phiên (giải phóng ${snekbox.formatBytes(res.freedBytes)}).`, 'success');
            refreshHistory();
          }
        }
      });
    });
    window.api.onDeployProgress?.(p => {
      const prog = document.querySelector('#deploy-progress');
      if (p.previewId === activePreviewId && prog && !prog.hidden) {
        document.querySelector('#deploy-progress-label').textContent = p.message || p.stage || 'Đang xử lý…';
        document.querySelector('#deploy-progress-bar').value = Number(p.percent || 0);
      }
    });
    switchDeployTab('run');
  }

  snekbox.modules.deploy = { init, initView, openForSite, refreshHistory, openRollbackModal, switchDeployTab };
})();
