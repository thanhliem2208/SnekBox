(() => {
  const snekbox = window.SnekBox;
  let scheduleDoc = null;
  let activeTab = 'list';

  async function confirmRestore(id, targetMode, targetName = '') {
    const request = { id, targetMode, targetName };
    const preview = await snekbox.invokeData(() => window.api.backupRestorePreview(request));
    if (!preview) return;
    const source = preview.sourceFiles
      ? `${preview.directory} · ${preview.sourceFiles} tệp (${preview.replacedFiles} ghi đè, ${preview.newFiles} tạo mới)`
      : 'Không có mã nguồn';
    const database = preview.database
      ? `${preview.database} tại ${preview.endpoint} · ${preview.databaseExists ? 'Sao lưu trước khi nhập' : 'Tạo mới'}`
      : 'Không có SQL';
    const moved = preview.originalDirectory && preview.originalDirectory !== preview.directory;
    const destinationNote = moved ? ` Thư mục trong bản sao: ${preview.originalDirectory}.` : '';
    const configNote = targetMode === 'new' && preview.sourceFiles && !preview.database
      ? ' Kiểm tra kết nối DB trong cấu hình dự án trước khi bật site.' : '';
    snekbox.modal.confirmAction({
      title: `Phục hồi ${preview.project}`,
      description: `Mã nguồn: ${source}. DB: ${database}.${destinationNote}${configNote}`,
      confirmLabel: 'Phục hồi vào đích này',
      danger: true,
      onConfirm: async () => {
        const report = await snekbox.invokeData(() => window.api.backupRestore({ ...request, preview }));
        if (!report) return;
        const state = { done: 'Hoàn tất', failed: 'Lỗi', skipped: 'Bỏ qua', pending: 'Chưa chạy' };
        const labels = { extract: 'Giải nén', source: 'Mã nguồn', database: 'Database', site: 'Đăng ký site', report: 'Lưu hồ sơ phục hồi' };
        const rows = Object.entries(report.steps || {}).map(([key, value]) => ({ label: labels[key] || key, value: state[value] || value }));
        const lines = [
          report.error,
          report.recoveryDirectory && `Hồ sơ phục hồi: ${report.recoveryDirectory}`,
          report.safetyBackup && `Bản sao SQL trước khi ghi: ${report.safetyBackup}`,
          report.junctionsSkipped?.length && `Liên kết thư mục cần xử lý thủ công: ${report.junctionsSkipped.map(item => item.rel).join(', ')}`,
          report.status === 'partial' && 'Đối chiếu các bước đã chạy trong restore.json. Khôi phục tệp đã thay thế từ thư mục source của hồ sơ. Kiểm tra SQL đã nhập trước khi chạy lại.'
        ].filter(Boolean);
        snekbox.modal.openDetailReport({
          title: report.ok ? 'Đã phục hồi' : 'Phục hồi chưa hoàn tất',
          rows,
          logText: lines.join('\n'),
          actions: report.recoveryDirectory ? [{
            label: 'Mở hồ sơ phục hồi',
            action: () => snekbox.request(() => window.api.openExternalPath(report.recoveryDirectory))
          }] : []
        });
      }
    });
  }

  function formatDateTime(iso) {
    if (!iso) return '—';
    const ts = Date.parse(iso);
    if (Number.isNaN(ts)) return iso;
    return new Date(ts).toLocaleString('vi-VN');
  }

  function switchBackupTab(tab) {
    activeTab = tab === 'schedule' ? 'schedule' : 'list';
    document.querySelectorAll('[data-bk-tab]').forEach(btn => {
      const active = btn.dataset.bkTab === activeTab;
      btn.classList.toggle('sub-tab--active', active);
      btn.setAttribute('aria-selected', String(active));
    });
    const listPane = document.querySelector('#bk-pane-list');
    const schedPane = document.querySelector('#bk-pane-schedule');
    if (listPane) listPane.hidden = activeTab !== 'list';
    if (schedPane) schedPane.hidden = activeTab !== 'schedule';
  }

  function populateSites() {
    const sites = snekbox.state.current?.sites || [];
    const createBtn = document.querySelector('#backup-create-btn');
    const saveSchedBtn = document.querySelector('#backup-sched-save');
    for (const selId of ['#backup-site-select', '#backup-sched-project']) {
      const sel = document.querySelector(selId);
      if (!sel) continue;
      const prev = sel.value;
      if (!sites.length) {
        sel.replaceChildren(Object.assign(snekbox.makeEl('option', 'field__option', '-- Chưa có dự án --'), { value: '' }));
        sel.disabled = true;
      } else {
        sel.disabled = false;
        sel.replaceChildren(
          ...sites.map(s => Object.assign(snekbox.makeEl('option', 'field__option', `${s.name}${s.dbName ? ' (' + s.dbName + ')' : ''}`), { value: s.name }))
        );
        if (sites.some(s => s.name === prev)) sel.value = prev;
      }
    }
    if (createBtn) createBtn.disabled = !sites.length;
    if (saveSchedBtn) saveSchedBtn.disabled = !sites.length;
  }

  function renderSchedule(doc) {
    scheduleDoc = doc || { items: [], needsProjectSelection: false };
    const items = Array.isArray(scheduleDoc.items) ? scheduleDoc.items : [];
    const countEl = document.querySelector('#backup-sched-count');
    if (countEl) {
      countEl.textContent = String(items.length);
      countEl.hidden = !items.length;
    }

    const legacyNotice = document.querySelector('#backup-sched-legacy-notice');
    if (legacyNotice) {
      if (scheduleDoc.needsProjectSelection) {
        legacyNotice.hidden = false;
        legacyNotice.textContent = `Cần chọn lại dự án cho lịch cũ (${scheduleDoc.legacy?.intervalHours || 24}h · giữ ${scheduleDoc.legacy?.retention || 10} bản) rồi bấm Lưu lịch.`;
        document.querySelector('#backup-sched-hours').value = scheduleDoc.legacy?.intervalHours || 24;
        document.querySelector('#backup-sched-retention').value = scheduleDoc.legacy?.retention || 10;
        switchBackupTab('schedule');
      } else {
        legacyNotice.hidden = true;
      }
    }

    const empty = document.querySelector('#backup-sched-empty');
    const wrap = document.querySelector('#backup-sched-table-wrap');
    const tbody = document.querySelector('#backup-sched-list');
    if (!tbody) return;
    if (empty) empty.hidden = Boolean(items.length);
    if (wrap) wrap.hidden = !items.length;
    if (!items.length) {
      tbody.replaceChildren();
      return;
    }

    tbody.replaceChildren(...items.map(item => {
      const tr = snekbox.makeEl('tr', 'data-table__row');
      const projCell = snekbox.makeEl('th', 'data-table__cell');
      projCell.scope = 'row';
      const projWrap = snekbox.makeEl('div', 'bk-proj-cell');
      projWrap.append(
        snekbox.makeEl('span', 'item-name__text', item.project),
        snekbox.makeEl('span', `status ${item.enabled ? 'status--running' : 'status--stopped'}`, item.enabled ? 'Bật' : 'Tắt')
      );
      if (item.lastError) {
        projWrap.append(snekbox.makeEl('span', 'sched-error-text', item.lastError));
      }
      projCell.append(projWrap);

      const cfgCell = snekbox.makeEl('td', 'data-table__cell', `${(item.type || 'full').toUpperCase()} · ${item.intervalHours}h · ${item.retention} bản`);
      const lastOkCell = snekbox.makeEl('td', 'data-table__cell', item.lastSuccessAt ? formatDateTime(item.lastSuccessAt) : '—');
      const nextCell = snekbox.makeEl('td', 'data-table__cell', item.enabled && item.nextRunAt ? formatDateTime(item.nextRunAt) : '—');

      const actCell = snekbox.makeEl('td', 'data-table__cell data-table__cell--actions');
      actCell.append(
        snekbox.button('Chạy', async () => {
          const res = await snekbox.invokeData(() => window.api.backupScheduleRunNow(item.project));
          if (res) {
            snekbox.toast(res.deduplicated ? `Lịch ${item.project} đang chờ trong hàng đợi.` : `Đã xếp lịch ${item.project}.`, 'success');
          }
        }, false, 'compact'),
        snekbox.button(item.enabled ? 'Tắt' : 'Bật', async () => {
          const nextItems = items.map(it => (it.project === item.project ? { ...it, enabled: !it.enabled } : it));
          const saved = await snekbox.invokeData(() => window.api.backupScheduleSet({ items: nextItems }));
          if (saved) renderSchedule(saved);
        }, false, 'quiet'),
        snekbox.button('Xóa', async () => {
          const nextItems = items.filter(it => it.project !== item.project);
          const saved = await snekbox.invokeData(() => window.api.backupScheduleSet({ items: nextItems }));
          if (saved) renderSchedule(saved);
        }, false, 'quiet')
      );

      tr.append(projCell, cfgCell, lastOkCell, nextCell, actCell);
      return tr;
    }));
  }

  async function loadSchedule() {
    const res = await window.api.backupScheduleGet().catch(() => null);
    if (!res?.ok || !res.data) return;
    renderSchedule(res.data);
  }

  async function loadBackups() {
    populateSites();
    loadSchedule();
    const tbody = document.querySelector('#backup-list');
    const empty = document.querySelector('#backup-empty');
    const wrap = document.querySelector('#backup-table-wrap');
    if (!tbody) return;
    const res = await snekbox.invokeData(() => window.api.backupList());
    if (!res) return;
    document.querySelector('#backup-count').textContent = `${res.length} bản`;
    if (empty) empty.hidden = Boolean(res.length);
    if (wrap) wrap.hidden = !res.length;
    if (!res.length) {
      tbody.replaceChildren();
      return;
    }
    tbody.replaceChildren(...res.map(bk => {
      const tr = snekbox.makeEl('tr', 'data-table__row');
      const projCell = snekbox.makeEl('th', 'data-table__cell');
      projCell.scope = 'row';
      projCell.append(snekbox.makeEl('span', 'item-name__text', bk.project));
      if (bk.junctions?.length) {
        projCell.append(snekbox.makeEl('span', 'tag-badge', ` ${bk.junctions.length} junction`));
      }
      const typeCell = snekbox.makeEl('td', 'data-table__cell');
      typeCell.append(snekbox.makeEl('span', 'tag-badge tag-badge--accent', bk.type.toUpperCase()));
      const dateCell = snekbox.makeEl('td', 'data-table__cell', snekbox.timeAgo(bk.createdAt));
      const sizeCell = snekbox.makeEl('td', 'data-table__cell', snekbox.formatBytes(bk.sizeBytes));
      const actCell = snekbox.makeEl('td', 'data-table__cell data-table__cell--actions');
      const restoreBtn = snekbox.button('Phục hồi', () => {
        snekbox.dropdown.openForButton(restoreBtn, [
          { label: `Phục hồi về ${bk.project}`, action: () => confirmRestore(bk.id, 'original') },
          { label: 'Phục hồi thành dự án mới…', action: () => {
            snekbox.modal.promptText({
              title: 'Phục hồi thành dự án mới',
              label: 'Tên dự án mới',
              defaultValue: `${bk.project}-restore`,
              confirmLabel: 'Phục hồi',
              onSubmit: name => confirmRestore(bk.id, 'new', name)
            });
          } }
        ]);
      }, false, 'quiet');

      actCell.append(
        snekbox.button('Kiểm tra', async () => {
          const v = await snekbox.invokeData(() => window.api.backupVerify(bk.id));
          if (v?.ok) snekbox.toast(`Hợp lệ (${v.entries} tệp).`, 'success');
          else snekbox.toast(v?.reason || 'Bản backup lỗi.', 'error');
        }, false, 'quiet'),
        snekbox.button('Thử', async () => {
          const box = document.querySelector('#backup-progress');
          box.hidden = false;
          let report = null;
          try {
            report = await snekbox.invokeData(() => window.api.backupTestRestore(bk.id, false));
          } finally {
            box.hidden = true;
          }
          if (!report) return;
          const lines = [
            `Dự án: ${report.project}`,
            `SHA-256: ${report.sha256Ok ? 'Hợp lệ' : 'KHÔNG HỢP LỆ'}`,
            `Số file trong source/: ${report.fileCount}`
          ];
          if (report.sampleFiles?.length) {
            lines.push('\nFile mẫu đối chiếu:');
            for (const f of report.sampleFiles) {
              lines.push(`- ${f.path} (${snekbox.formatBytes(f.size)} · sha256:${f.sha256Prefix})`);
            }
          }
          if (report.dbChecked) {
            lines.push(`\nDatabase tạm: ${report.tableCount} bảng`);
            for (const t of (report.sampleTables || [])) {
              lines.push(`- ${t.table}: ${t.rowCount} dòng${t.sampleRow ? ' · mẫu: ' + JSON.stringify(t.sampleRow) : ''}`);
            }
          }
          if (report.warnings?.length) {
            lines.push('\nCảnh báo:');
            for (const w of report.warnings) lines.push(`- ${w}`);
          }
          if (report.errors?.length) {
            lines.push('\nLỗi:');
            for (const e of report.errors) lines.push(`- ${e}`);
          }
          snekbox.modal.openDetailReport({
            title: `Thử phục hồi: ${bk.project}`,
            rows: [
              { label: 'Kết luận', value: report.ok ? 'ĐẠT' : 'LỖI' },
              { label: 'SHA-256', value: report.sha256Ok ? 'Hợp lệ' : 'Sai checksum' },
              { label: 'File mẫu', value: `${report.fileCount} file` },
              { label: 'Database tạm', value: report.dbChecked ? `${report.tableCount} bảng` : 'Bỏ qua' },
              { label: 'Dọn tạm', value: report.cleanedUp ? 'Sạch' : 'Cần kiểm tra' }
            ],
            logText: lines.join('\n')
          });
        }, false, 'quiet'),
        restoreBtn,
        snekbox.button('Xóa', () => {
          snekbox.modal.confirmAction({
            title: 'Xóa bản backup',
            description: `Xóa vĩnh viễn ${bk.file}?`,
            confirmLabel: 'Xóa',
            danger: true,
            onConfirm: async () => {
              await snekbox.request(() => window.api.backupDelete(bk.id), 'Đã xóa backup.');
              loadBackups();
            }
          });
        }, false, 'quiet')
      );
      tr.append(projCell, typeCell, dateCell, sizeCell, actCell);
      return tr;
    }));
  }

  function init() {
    document.querySelector('#backup-refresh-btn')?.addEventListener('click', loadBackups);
    document.querySelector('#backup-open-folder')?.addEventListener('click', () => snekbox.request(() => window.api.openPath('backups')));
    document.querySelectorAll('[data-bk-tab]').forEach(btn => {
      btn.addEventListener('click', () => switchBackupTab(btn.dataset.bkTab));
    });
    document.querySelector('#backup-create-btn')?.addEventListener('click', async () => {
      const name = document.querySelector('#backup-site-select').value;
      if (!name) {
        snekbox.toast('Chưa có dự án để sao lưu.', 'warning');
        return;
      }
      const type = document.querySelector('#backup-type-select').value;
      const note = document.querySelector('#backup-note-input').value.trim();
      const box = document.querySelector('#backup-progress');
      box.hidden = false;
      try {
        const res = await snekbox.invokeData(() => window.api.backupCreate({ name, type, note }));
        if (res) {
          snekbox.toast(`Đã tạo backup ${res.file}.`, 'success');
          document.querySelector('#backup-note-input').value = '';
          loadBackups();
        }
      } finally {
        box.hidden = true;
      }
    });
    document.querySelector('#backup-sched-save')?.addEventListener('click', async () => {
      const project = document.querySelector('#backup-sched-project').value;
      if (!project) {
        snekbox.toast('Chưa có dự án để lập lịch.', 'warning');
        return;
      }
      const existing = (scheduleDoc?.items || []).find(it => it.project === project);
      const saved = await snekbox.invokeData(() => window.api.backupScheduleSet({
        project,
        enabled: document.querySelector('#backup-sched-enabled').checked,
        type: document.querySelector('#backup-sched-type').value,
        intervalHours: Number(document.querySelector('#backup-sched-hours').value) || 24,
        retention: Number(document.querySelector('#backup-sched-retention').value) || 10,
        lastRunAt: existing?.lastRunAt || '',
        lastSuccessAt: existing?.lastSuccessAt || '',
        lastBackupId: existing?.lastBackupId || ''
      }));
      if (saved) {
        renderSchedule(saved);
        snekbox.toast(`Đã lưu lịch ${project}.`, 'success');
      }
    });
    window.api.onBackupProgress?.(p => {
      const box = document.querySelector('#backup-progress');
      if (box && !box.hidden) {
        document.querySelector('#backup-progress-label').textContent = p.label || 'Đang backup…';
        document.querySelector('#backup-progress-bar').value = Number(p.percent || 0);
      }
    });
    window.api.onBackupScheduleUpdate?.(doc => renderSchedule(doc));
    switchBackupTab('list');
  }

  snekbox.modules.backup = { init, loadBackups, populateSites, renderSchedule, switchBackupTab };
})();
