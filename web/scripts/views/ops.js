// ============================================================================
// views/ops.js · 运营后台
// 四个工作面：轮次、管理员、积分修正、逆转券。默认只渲染当前 tab，避免一次拉全。
// ============================================================================

import { api, http } from '../api.js';
import {
  $,
  $$,
  chip,
  confirmDialog,
  drawer,
  emptyState,
  esc,
  fmtFullDateTime,
  fmtInt,
  parseCnTime,
  splitDuration,
  toast,
} from '../ui.js';
import { can, invalidateClans, PERM, PERM_LABEL, session } from '../session.js';

const TABS = [
  { id: 'round', label: '轮次', perms: [PERM.ROUND, PERM.PUBLISH] },
  { id: 'admins', label: '管理员', perms: [PERM.ADMIN] },
  { id: 'score', label: '积分修正', perms: [PERM.SCORE] },
  { id: 'tickets', label: '逆转券', perms: [PERM.WORM] },
];

/** 权限片：默认中性，只有「添加时间 / 发布 40 时间」这类高危权限单独着色 */
const SPECIAL_POWER = new Set([4, 8]);

function powerChips(ids) {
  if (!ids || !ids.length) return '<span class="muted">无</span>';
  return ids
    .map(
      (id) =>
        `<span class="chip${SPECIAL_POWER.has(id) ? ' chip--partner' : ''}">${esc(
          PERM_LABEL[id] || id,
        )}</span>`,
    )
    .join(' ');
}

const ALLIANCES = [
  { value: 0, label: '积分O盟' },
  { value: 1, label: '橘盟互刷' },
  { value: 2, label: '积分N盟' },
  { value: 3, label: '积分晋盟' },
  { value: 4, label: '黑白不战' },
  { value: 5, label: '未加盟' },
  { value: 6, label: '积分G盟' },
  { value: 7, label: '互刷Z盟' },
];

export async function opsView(view, params, ctx) {
  // 只保留当前身份有权限的 tab，避免点进去看到一片「只读」或权限报错
  const tabs = TABS.filter((item) => item.perms.some((perm) => can(perm)));

  if (!tabs.length) {
    view.innerHTML = `<div class="page-head rise rise-1">
        <div>
          <h1 class="page-title">运营后台</h1>
          <p class="page-sub">当前身份没有任何后台权限</p>
        </div>
        <div class="page-actions"><a class="btn" href="#/desk">回指挥台</a></div>
      </div>
      <section class="panel rise rise-2"><div class="panel__body">${emptyState(
        '这里没有你需要的东西',
        '运营后台按权限开放：轮次、管理员、积分修正、逆转券。需要某项权限请找超管在「管理员」里授予。',
      )}</div></section>`;
    return;
  }

  const requested = params.get('tab');
  const tab = tabs.some((item) => item.id === requested) ? requested : tabs[0].id;

  view.innerHTML = `
    <div class="page-head rise rise-1">
      <div>
        <h1 class="page-title">运营后台</h1>
        <p class="page-sub">${tabs.map((item) => item.label).join(' · ')}</p>
      </div>
      <div class="page-actions page-actions--inline">
        <a class="btn" href="#/desk">回指挥台</a>
      </div>
    </div>

    <div class="ops">
      <div class="ops__tabs rise rise-2" role="tablist">
        ${tabs
          .map(
            (item) =>
              `<button class="ops__tab" type="button" role="tab" data-tab="${item.id}" aria-selected="${
                item.id === tab
              }">${item.label}</button>`,
          )
          .join('')}
      </div>
      <div id="opsBody" class="rise rise-3"></div>
    </div>`;

  $$('[data-tab]', view).forEach((button) => {
    button.addEventListener('click', () => {
      if (button.dataset.tab === tab) return;
      location.hash = `#/ops?tab=${button.dataset.tab}`;
    });
  });

  const body = $('#opsBody');
  body.innerHTML = `<span class="skeleton" style="display:block;height:180px"></span>`;

  try {
    if (tab === 'round') await renderRound(body, ctx);
    else if (tab === 'admins') await renderAdmins(body, ctx);
    else if (tab === 'score') await renderScore(body, ctx);
    else await renderTickets(body, ctx);
  } catch (error) {
    if (!ctx.alive()) return;
    body.innerHTML = emptyState('这个面板没能加载', error.message);
  }
}

// ------------------------------------------------------------------ 轮次
async function renderRound(body, ctx) {
  const round = session.round;
  let published = null;
  try {
    published = await api('/time/jin/');
  } catch {
    published = null;
  }
  if (!ctx.alive()) return;

  const target = parseCnTime(round?.time);
  let remainText = '—';
  let mode = 'idle';
  if (target) {
    if (round.lock) {
      const remain = target - Date.now();
      remainText = remain > 0 ? splitDuration(remain).clock : '已过点';
      mode = remain > 0 ? 'live' : 'done';
    } else {
      remainText = splitDuration(Date.now() - target).short;
      mode = 'done';
    }
  }

  body.innerHTML = `
    <div class="ops__grid">
      <section class="panel">
        <header class="panel__head">
          <h2 class="panel__title">当前轮次</h2>
          ${round ? chip(round.lock ? '未开启' : '已开启', round.lock ? 'idle' : 'win') : chip('无轮次', 'idle')}
        </header>
        <div class="panel__body stack">
          ${
            round
              ? `<div class="spec">
                  <div class="cell"><span class="cell__label">轮次编号</span><span class="cell__value cell__value--num">${esc(
                    round.id,
                  )}</span></div>
                  <div class="cell"><span class="cell__label">50 时间</span><span class="cell__value cell__value--num">${esc(
                    round.time,
                  )}</span></div>
                  <div class="cell"><span class="cell__label">40 时间</span><span class="cell__value cell__value--num">${esc(
                    published?.time ?? '—',
                  )}</span></div>
                  <div class="cell"><span class="cell__label">判定方向</span><span class="cell__value">${
                    round.judge ? '高胜' : '低胜'
                  }</span></div>
                  <div class="cell"><span class="cell__label">${round.lock ? '距开战' : '已开战'}</span><span class="cell__value cell__value--num">${esc(
                    remainText,
                  )}</span></div>
                </div>
                <div class="row wrap" style="gap:8px">
                  <button class="btn btn--sm" type="button" id="refreshRound">刷新</button>
                  ${
                    can(PERM.ROUND)
                      ? `<button class="btn btn--sm btn--danger" type="button" id="openNext">开启下一轮</button>`
                      : ''
                  }
                </div>
                ${
                  round.lock
                    ? `<p class="hint">这一轮还没开启：登记、查询等操作仍按上一轮走，点「开启下一轮」之后才切到本轮。</p>`
                    : `<p class="hint">开启下一轮会把最新一轮打开，并冻结长期（默认 60 天，可配置）没有登记动作的正常部落。</p>`
                }`
              : `<p class="hint">当前身份没有可用的轮次（需要绑定正常部落，或使用超管身份）。</p>`
          }
        </div>
      </section>

      <section class="panel">
        <header class="panel__head"><h2 class="panel__title">50 时间</h2></header>
        <form class="panel__body stack" id="roundTimeForm">
          <div class="field">
            <label class="field__label" for="roundTime">50 人时间（东八区）</label>
            <input class="input input--mono" id="roundTime" type="datetime-local" ${
              round ? `value="${esc(String(round.time).replace(/\//g, '-').replace(' ', 'T').slice(0, 16))}"` : ''
            } />
            <p class="hint">最新一轮已开启时，保存就是发布下一轮（状态「未开启」，登记等操作仍按上一轮）；下一轮还没开启时，保存是应急改本轮 50 时间。</p>
          </div>
          <button class="btn btn--primary" type="submit" ${
            can(PERM.ROUND) ? '' : 'disabled title="需要「添加时间」权限"'
          }>保存 50 时间</button>
        </form>
      </section>

      <section class="panel">
        <header class="panel__head">
          <h2 class="panel__title">40 时间</h2>
          ${published ? chip(published.time === '待发布' ? '待发布' : '已发布', published.time === '待发布' ? 'idle' : 'win') : ''}
        </header>
        <form class="panel__body stack" id="publishForm">
          <div class="field">
            <label class="field__label" for="publishTime">40 人时间（留空表示置为待发布）</label>
            <input class="input input--mono" id="publishTime" type="datetime-local" />
            <p class="hint">只有未开启的轮次可以发布或应急修改 40 时间，开启后锁死。</p>
          </div>
          <button class="btn" type="submit" ${
            !can(PERM.PUBLISH)
              ? 'disabled title="需要「发布 40 时间」权限"'
              : !round?.lock
                ? 'disabled title="最新一轮已开启，40 时间已锁死"'
                : ''
          }>保存 40 时间</button>
        </form>
      </section>
    </div>`;

  $('#refreshRound')?.addEventListener('click', () => location.reload());

  $('#roundTimeForm')?.addEventListener('submit', async (event) => {
    event.preventDefault();
    const value = $('#roundTime').value;
    if (!value) {
      toast('先选一个时间', 'err');
      return;
    }
    try {
      const data = await http.post('/time/', { time: value.replace('T', ' ') });
      session.round = data;
      toast(
        data.created && data.lock
          ? `已新建下一轮 ${data.id}（未开启），点「开启下一轮」后生效`
          : '开战时间已更新',
        'ok',
      );
      await opsView($('#view'), new URLSearchParams({ tab: 'round' }), { alive: () => true });
    } catch (error) {
      toast(error.message, 'err');
    }
  });

  $('#openNext')?.addEventListener('click', async () => {
    const ok = await confirmDialog({
      title: '开启下一轮',
      text: '把最新一轮正式开启，并冻结长期（默认 60 天，可配置）没有登记动作的正常部落。开战后本轮登记才算数。',
      confirmText: '确认开启',
      danger: true,
    });
    if (!ok) return;
    try {
      await api('/time/lock/');
      toast('已开启', 'ok');
      location.reload();
    } catch (error) {
      toast(error.message, 'err');
    }
  });

  $('#publishForm')?.addEventListener('submit', async (event) => {
    event.preventDefault();
    const value = $('#publishTime').value;
    try {
      await http.post('/time/jin/', value ? { time: value.replace('T', ' ') } : {});
      toast('已发布', 'ok');
      location.reload();
    } catch (error) {
      toast(error.message, 'err');
    }
  });
}

// ---------------------------------------------------------------- 管理员
async function renderAdmins(body, ctx) {
  const [powers] = await Promise.all([api('/user/admin/power/').catch(() => [])]);
  const alliance = 0;

  body.innerHTML = `
    <div class="clans__bar">
      <div class="field">
        <label class="field__label" for="adminAlliance">联盟</label>
        <select class="select" id="adminAlliance">
          ${ALLIANCES.map(
            (item) => `<option value="${item.value}" ${item.value === alliance ? 'selected' : ''}>${item.label}</option>`,
          ).join('')}
        </select>
      </div>
      <p class="hint" style="max-width:44ch">管理员按联盟隔离：同一联盟的管理员只能改本联盟部落与权限。</p>
    </div>
    <section class="panel">
      <header class="panel__head">
        <h2 class="panel__title">管理员列表</h2>
        <span class="toolbar__count" id="adminCount">—</span>
      </header>
      <div class="panel__body panel__body--flush" id="adminBody">
        <span class="skeleton" style="display:block;height:140px;margin:16px"></span>
      </div>
    </section>`;

  const listNode = $('#adminBody');

  const load = async (allianceValue) => {
    listNode.innerHTML = `<span class="skeleton" style="display:block;height:120px;margin:16px"></span>`;
    try {
      const admins = await api('/user/admin/', { query: { unionchoices: allianceValue } });
      if (!ctx.alive()) return;
      $('#adminCount').textContent = `${admins.length} 人`;
      listNode.innerHTML = admins.length
        ? `<div class="table-wrap"><table class="table table--admins">
            <thead>
              <tr><th>身份号</th><th>昵称</th><th>联盟</th><th>权限</th><th style="text-align:right">操作</th></tr>
            </thead>
            <tbody>
              ${admins
                .map(
                  (admin) => `<tr>
                    <td class="cell-num">${esc(admin.openid)}</td>
                    <td class="cell-strong">${esc(admin.name || '未设置')}</td>
                    <td>${chip(admin.union, 'idle', false)}</td>
                    <td>${powerChips(admin.admin_power)}</td>
                    <td class="cell-actions">
                      <button class="btn btn--sm" type="button" data-admin="${esc(admin.openid)}" data-name="${esc(
                        admin.name || '',
                      )}" data-powers="${(admin.admin_power || []).join(',')}">编辑</button>
                    </td>
                  </tr>`,
                )
                .join('')}
            </tbody>
          </table></div>`
        : `<div class="panel__body">${emptyState('该联盟暂无管理员', '在部落档案里给联络员升权限，或在下方用身份号添加。')}</div>`;

      $$('[data-admin]', listNode).forEach((button) => {
        button.addEventListener('click', () => openAdminEditor(button, powers, () => load(allianceValue)));
      });
    } catch (error) {
      listNode.innerHTML = `<div class="panel__body">${emptyState('没能取到管理员', error.message)}</div>`;
    }
  };

  $('#adminAlliance')?.addEventListener('change', (event) => load(Number(event.target.value)));
  await load(alliance);
}

function openAdminEditor(button, powers, onSaved) {
  const id = Number(button.dataset.admin);
  const name = button.dataset.name;
  const current = new Set(
    String(button.dataset.powers || '')
      .split(',')
      .filter(Boolean)
      .map(Number),
  );

  drawer({
    title: '编辑管理员',
    subtitle: `身份 ${id}`,
    body: `
      <div class="field">
        <label class="field__label" for="adminName">显示名称</label>
        <input class="input" id="adminName" value="${esc(name)}" placeholder="例如：G盟-老王" />
      </div>
      <div class="stack" style="gap:8px">
        <span class="field__label">权限</span>
        <div class="power-grid">
          ${powers
            .map(
              (power) => `<label class="check">
                <input type="checkbox" value="${power.id}" ${current.has(power.id) ? 'checked' : ''} />
                <span>${esc(power.name)}</span>
              </label>`,
            )
            .join('')}
        </div>
        <p class="hint">非超管无法授予「添加时间」「发布 40 时间」；全部取消即移除该管理员。</p>
      </div>`,
    foot: `<button class="btn" type="button" data-close>取消</button>
      <button class="btn btn--primary" type="button" id="saveAdmin">保存</button>`,
    onMount: (panel, close) => {
      panel.querySelector('#saveAdmin')?.addEventListener('click', async (event) => {
        const target = event.currentTarget;
        const ids = Array.from(panel.querySelectorAll('.power-grid input:checked'))
          .map((input) => Number(input.value))
          .join(',');
        target.disabled = true;
        try {
          await http.put('/user/admin/', {
            id,
            name: panel.querySelector('#adminName').value.trim(),
            admin_power_ids: ids || '0',
          });
          toast('权限已更新', 'ok');
          close();
          await onSaved();
        } catch (error) {
          target.disabled = false;
          toast(error.message, 'err');
        }
      });
    },
  });
}

// ---------------------------------------------------------------- 积分修正
async function renderScore(body, ctx) {
  body.innerHTML = `
    <div class="ops__grid">
      <section class="panel">
        <header class="panel__head">
          <h2 class="panel__title">单条积分修正</h2>
          ${can(PERM.SCORE) ? chip('有权限', 'accent') : chip('只读', 'idle')}
        </header>
        <form class="panel__body stack" id="scoreForm">
          <div class="field">
            <label class="field__label" for="scoreTag">部落标签</label>
            <input class="input input--mono" id="scoreTag" placeholder="#2Y0LUYQ8" autocomplete="off" />
          </div>
          <div class="form-grid form-grid--2">
            <div class="field">
              <label class="field__label" for="scoreValue">修正分值</label>
              <input class="input input--mono" id="scoreValue" type="number" min="-4" max="4" value="2" />
            </div>
            <div class="field">
              <label class="field__label" for="scoreOffset">轮次偏移</label>
              <select class="select" id="scoreOffset">
                <option value="0">当前轮</option>
                <option value="1">上一轮</option>
                <option value="2">上上轮</option>
              </select>
            </div>
          </div>
          <div class="row wrap" style="gap:8px">
            <button class="btn btn--primary" type="submit" ${
              can(PERM.SCORE) ? '' : 'disabled title="需要「修改积分」权限"'
            }>提交修正</button>
            <button class="btn" type="button" id="scoreUndo" ${
              can(PERM.SCORE) ? '' : 'disabled'
            }>撤销该条（置 0）</button>
          </div>
          <p class="hint">分值 −4…4；置 0 表示撤销已有修正。对手是寄生虫时允许负分。</p>
        </form>
      </section>

      <section class="panel">
        <header class="panel__head"><h2 class="panel__title">最近 10 条</h2></header>
        <div class="panel__body panel__body--flush" id="scoreList">
          <span class="skeleton" style="display:block;height:120px;margin:16px"></span>
        </div>
      </section>

      <section class="panel">
        <header class="panel__head">
          <h2 class="panel__title">按联盟批量调分</h2>
          ${chip('危险', 'lose')}
        </header>
        <form class="panel__body stack" id="bulkForm">
          <div class="form-grid form-grid--2">
            <div class="field">
              <label class="field__label" for="bulkScore">增减分值</label>
              <input class="input input--mono" id="bulkScore" type="number" value="1" />
            </div>
            <div class="field">
              <label class="field__label" for="bulkMax">临界分（低于它才处理）</label>
              <input class="input input--mono" id="bulkMax" type="number" value="-200" />
            </div>
          </div>
          <button class="btn btn--danger" type="submit" ${
            can(PERM.ADMIN) ? '' : 'disabled title="需要「添加管理员」权限"'
          }>执行批量调分</button>
          <p class="hint">只作用于你自己联盟、积分低于临界值、且存在非合作记录的部落；每部落每轮只动一次。</p>
        </form>
      </section>
    </div>`;

  const loadList = async () => {
    const node = $('#scoreList');
    try {
      const items = await api('/score/change/');
      if (!ctx.alive()) return;
      node.innerHTML = items.length
        ? `<div class="feed">${items
            .map(
              (item) => `<div class="feed__item">
                <span class="feed__tag">${esc(item.record?.tag || '—')}</span>
                <span class="cell-strong">${item.score > 0 ? '+' : ''}${esc(item.score)}</span>
                <span class="tag">${esc(fmtFullDateTime(item.create_time))}</span>
              </div>`,
            )
            .join('')}</div>`
        : `<div class="panel__body">${emptyState('暂无修正记录', '每一次积分修正都会留痕。')}</div>`;
    } catch (error) {
      node.innerHTML = `<div class="panel__body"><p class="hint hint--err">${esc(error.message)}</p></div>`;
    }
  };

  const submitScore = async (score) => {
    const tag = normalizeTag($('#scoreTag').value);
    if (!tag.startsWith('#')) {
      toast('先填部落标签', 'err');
      return;
    }
    const offset = Number($('#scoreOffset').value);
    try {
      await http.post('/score/change/', { tag, score, time_offset: offset });
      toast('已提交', 'ok');
      await loadList();
      invalidateClans();
    } catch (error) {
      toast(error.message, 'err');
    }
  };

  $('#scoreForm')?.addEventListener('submit', async (event) => {
    event.preventDefault();
    await submitScore(Number($('#scoreValue').value));
  });

  $('#scoreUndo')?.addEventListener('click', async () => {
    const ok = await confirmDialog({
      title: '撤销积分修正',
      text: '把该部落本轮记录的积分修正置 0 并回滚分值。若本就无修正，后端会拒绝。',
      confirmText: '确认撤销',
      danger: true,
    });
    if (!ok) return;
    await submitScore(0);
  });

  $('#bulkForm')?.addEventListener('submit', async (event) => {
    event.preventDefault();
    const updateScore = Number($('#bulkScore').value);
    const maxScore = Number($('#bulkMax').value);
    const ok = await confirmDialog({
      title: '批量调分',
      text: `把自己联盟内积分低于 <b>${esc(maxScore)}</b> 的部落统一 <b>${
        updateScore > 0 ? '+' : ''
      }${esc(updateScore)}</b> 分，并平移其历史积分基准。此操作不可逐条还原。`,
      confirmText: '确认执行',
      danger: true,
    });
    if (!ok) return;
    try {
      const data = await http.put('/all/score/update/', { update_score: updateScore, max_score: maxScore });
      toast(`已处理 ${data?.union || ''}`, 'ok');
      invalidateClans();
      await loadList();
    } catch (error) {
      toast(error.message, 'err');
    }
  });

  await loadList();
}

// ---------------------------------------------------------------- 逆转券
async function renderTickets(body, ctx) {
  body.innerHTML = `
    <div class="ops__grid">
      <section class="panel">
        <header class="panel__head">
          <h2 class="panel__title">未使用汇总</h2>
          <span class="toolbar__count" id="ticketCount">—</span>
        </header>
        <div class="panel__body panel__body--flush" id="ticketList">
          <span class="skeleton" style="display:block;height:140px;margin:16px"></span>
        </div>
      </section>

      <section class="panel">
        <header class="panel__head"><h2 class="panel__title">发放逆转券</h2></header>
        <form class="panel__body stack" id="ticketForm">
          <div class="field">
            <label class="field__label" for="ticketTag">部落标签</label>
            <input class="input input--mono" id="ticketTag" placeholder="#2Y0LUYQ8" autocomplete="off" />
          </div>
          <div class="field">
            <label class="field__label" for="ticketAmount">张数（1–100）</label>
            <input class="input input--mono" id="ticketAmount" type="number" min="1" max="100" value="1" />
          </div>
          <button class="btn btn--primary" type="submit" ${
            can(PERM.WORM) ? '' : 'disabled title="需要「添加寄生虫」权限"'
          }>发放</button>
          <p class="hint">点击左侧部落可以查看该部落的券并逐张删除。</p>
        </form>
      </section>
    </div>`;

  const listNode = $('#ticketList');

  try {
    const rows = await api('/sure/win/all');
    if (!ctx.alive()) return;
    $('#ticketCount').textContent = `${rows.length} 个部落`;
    listNode.innerHTML = rows.length
      ? `<div class="table-wrap"><table class="table table--rows-clickable">
          <thead><tr><th>部落</th><th>联盟</th><th style="text-align:right">未使用</th></tr></thead>
          <tbody>
            ${rows
              .map(
                (row) => `<tr data-ticket-tag="${esc(row.tag__tag)}">
                  <td>
                    <div class="cell-strong">${esc(row.tag__name || '—')}</div>
                    <div class="cell-tag">${esc(row.tag__tag)}</div>
                  </td>
                  <td>${chip(row.tag__union, 'idle', false)}</td>
                  <td class="cell-num">${esc(row.num)}</td>
                </tr>`,
              )
              .join('')}
          </tbody>
        </table></div>`
      : `<div class="panel__body">${emptyState('没有未使用的逆转券', '发放后这里会按部落聚合未使用的张数。')}</div>`;

    $$('[data-ticket-tag]', listNode).forEach((row) => {
      row.addEventListener('click', () => openTickets(row.dataset.ticketTag, () => renderTickets(body, ctx)));
    });
  } catch (error) {
    listNode.innerHTML = `<div class="panel__body">${emptyState('没能取到逆转券', error.message)}</div>`;
  }

  $('#ticketForm')?.addEventListener('submit', async (event) => {
    event.preventDefault();
    const tag = normalizeTag($('#ticketTag').value);
    const num = Number($('#ticketAmount').value);
    if (!tag.startsWith('#')) {
      toast('先填部落标签', 'err');
      return;
    }
    try {
      await http.post('/sure/win/', { my_tag: tag, num });
      toast(`已发放 ${num} 张`, 'ok');
      await renderTickets($('#opsBody'), ctx);
    } catch (error) {
      toast(error.message, 'err');
    }
  });
}

async function openTickets(tag, onChanged) {
  try {
    const tickets = await api('/sure/win/', { query: { tag } });
    drawer({
      title: '逆转券',
      subtitle: tag,
      body: tickets.length
        ? `<div class="contacts">${tickets
            .map(
              (ticket) => `<div class="contact">
                <span class="contact__id">#${esc(ticket.id)}</span>
                <span class="dim">${esc(ticket.create_time || '—')}</span>
                <span class="contact__qq">${ticket.time ? `已用于 ${esc(ticket.time)}` : '未使用'}</span>
                ${
                  can(PERM.WORM)
                    ? `<button class="btn btn--sm btn--danger" type="button" data-ticket="${esc(ticket.id)}">删除</button>`
                    : ''
                }
              </div>`,
            )
            .join('')}</div>`
        : `<p class="hint">该部落没有逆转券记录。</p>`,
      onMount: (panel, close) => {
        panel.querySelectorAll('[data-ticket]').forEach((button) => {
          button.addEventListener('click', async () => {
            const ok = await confirmDialog({
              title: '删除逆转券',
              text: `删除第 ${esc(button.dataset.ticket)} 号逆转券，删除后无法恢复。`,
              confirmText: '确认删除',
              danger: true,
            });
            if (!ok) return;
            try {
              await api(`/sure/win/${encodeURIComponent(button.dataset.ticket)}`);
              toast('已删除', 'ok');
              close();
              if (onChanged) await onChanged();
            } catch (error) {
              toast(error.message, 'err');
            }
          });
        });
      },
    });
  } catch (error) {
    toast(error.message, 'err');
  }
}

function normalizeTag(raw) {
  let value = String(raw || '')
    .toUpperCase()
    .replace(/[\s　]+/g, '')
    .replace(/[井＃]/g, '#')
    .replace(/O/g, '0');
  if (value && !value.startsWith('#')) value = `#${value}`;
  return value;
}
