// ============================================================================
// views/records.js · 对战记录
// 两个视角：本轮全站（找异常、就地修）+ 单个部落历史（看趋势、核对积分链）
// ============================================================================

import { api, http } from '../api.js';
import {
  $,
  $$,
  chip,
  confirmDialog,
  emptyState,
  esc,
  fmtInt,
  resultWithReverse,
  skeletonTable,
  stateChip,
  toast,
} from '../ui.js';
import { can, myNormalClans, PERM, session } from '../session.js';

const FILTERS = [
  { id: 'all', label: '全部', test: () => true },
  { id: 'partner', label: '合作联盟', test: (row) => row.state === '合作联盟' },
  {
    id: 'bad',
    label: '异常',
    test: (row) => ['对手冻结', '寄生虫', '匹配失败'].includes(row.state),
  },
  {
    id: 'normal',
    label: '本盟匹配',
    test: (row) => row.state === '本盟匹配',
  },
];

export async function recordsView(view, params, ctx) {
  const tab = params.get('tab') === 'history' ? 'history' : 'now';
  const normal = myNormalClans();
  const clanTag = params.get('tag') || normal[0]?.tag || '';
  const recordType = params.get('type') === '2' ? '2' : '0';

  view.innerHTML = `
    <div class="page-head rise rise-1">
      <div>
        <h1 class="page-title">对战记录</h1>
        <p class="page-sub">${
          session.round ? `本轮 ${esc(session.round.id)}` : '无开启轮次'
        } · 登记明细与积分基准</p>
      </div>
      <div class="page-actions">
        <a class="btn btn--primary" href="#/register">去登记</a>
      </div>
    </div>

    <div class="toolbar rise rise-2" role="group" aria-label="记录范围">
      <div class="seg" role="tablist">
        <button type="button" role="tab" data-tab="now" aria-selected="${tab === 'now'}">本轮全站</button>
        <button type="button" role="tab" data-tab="history" aria-selected="${tab === 'history'}">部落历史</button>
      </div>
      <div id="historyControls" class="row wrap" style="gap:8px;${tab === 'history' ? '' : 'display:none'}">
        ${
          normal.length
            ? `<select class="select" id="recordClan" style="min-width:200px;max-width:260px" aria-label="选择部落">
                ${normal
                  .map(
                    (clan) =>
                      `<option value="${esc(clan.tag)}" ${clan.tag === clanTag ? 'selected' : ''}>${esc(
                        clan.name || '(未命名)',
                      )} · ${esc(clan.tag)}</option>`,
                  )
                  .join('')}
              </select>
              <div class="seg" role="group" aria-label="记录类型">
                <button type="button" data-type="0" aria-selected="${recordType === '0'}">全部</button>
                <button type="button" data-type="2" aria-selected="${recordType === '2'}">仅合作</button>
              </div>`
            : '<span class="hint">没有绑定正常部落，只能查看本轮全站记录。</span>'
        }
      </div>
    </div>

    <section class="panel rise rise-3">
      <header class="panel__head">
        <div class="toolbar" style="margin:0;gap:8px">
          <div class="seg" id="filterSeg" role="group" aria-label="按状态筛选">
            ${FILTERS.map(
              (item, index) =>
                `<button type="button" data-filter="${item.id}" aria-selected="${index === 0}">${item.label}</button>`,
            ).join('')}
          </div>
          <div class="toolbar__search">
            <label class="sr-only" for="recordSearch">搜索部落</label>
            <input class="input" id="recordSearch" type="search" placeholder="搜部落名或标签" autocomplete="off" />
          </div>
        </div>
        <span class="toolbar__count" id="recordCount">—</span>
      </header>
      <div class="panel__body panel__body--flush" id="recordsBody">
        ${skeletonTable(6, 6)}
      </div>
    </section>`;

  let rows = [];
  let activeFilter = 'all';
  let keyword = '';

  const body = $('#recordsBody');
  const countNode = $('#recordCount');

  const paint = () => {
    const test = FILTERS.find((item) => item.id === activeFilter)?.test || (() => true);
    const lower = keyword.trim().toLowerCase();
    const filtered = rows.filter((row) => {
      if (!test(row)) return false;
      if (!lower) return true;
      const haystack = [
        row.tag,
        row.opponent_clan?.name,
        row.opponent_clan?.tag,
        row.my_clan?.name,
        row.my_clan?.union,
      ]
        .filter(Boolean)
        .join(' ')
        .toLowerCase();
      return haystack.includes(lower);
    });

    if (countNode) countNode.textContent = `${filtered.length} / ${rows.length} 条`;
    body.innerHTML = filtered.length
      ? tab === 'now'
        ? renderNowTable(filtered)
        : renderHistoryTable(filtered)
      : `<div class="panel__body">${emptyState('没有符合条件的记录', '换个筛选条件或清空搜索词再试。')}</div>`;

    if (tab === 'now') wireRowActions();
  };

  const load = async () => {
    body.innerHTML = skeletonTable(6, tab === 'now' ? 5 : 6);
    try {
      rows =
        tab === 'now'
          ? (await api('/record/now/time/')) || []
          : clanTag
            ? (await api('/record/', { query: { tag: clanTag, type: recordType } })) || []
            : [];
      if (!ctx.alive()) return;
      paint();
    } catch (error) {
      if (!ctx.alive()) return;
      body.innerHTML = `<div class="panel__body">${emptyState('没能取到记录', error.message)}</div>`;
      if (countNode) countNode.textContent = '—';
    }
  };

  const navigate = (next) => {
    const search = new URLSearchParams({ tab });
    if (tab === 'history' && next.tag) search.set('tag', next.tag);
    if (tab === 'history' && next.type) search.set('type', next.type);
    location.hash = `#/records?${search.toString()}`;
  };

  $$('[data-tab]', view).forEach((button) => {
    button.addEventListener('click', () => {
      if (button.dataset.tab === tab) return;
      const search = new URLSearchParams({ tab: button.dataset.tab });
      if (button.dataset.tab === 'history' && clanTag) search.set('tag', clanTag);
      location.hash = `#/records?${search.toString()}`;
    });
  });

  $('#recordClan')?.addEventListener('change', (event) => navigate({ tag: event.target.value }));
  $$('[data-type]', view).forEach((button) => {
    button.addEventListener('click', () => navigate({ tag: clanTag, type: button.dataset.type }));
  });

  $$('[data-filter]', view).forEach((button) => {
    button.addEventListener('click', () => {
      activeFilter = button.dataset.filter;
      $$('[data-filter]', view).forEach((item) =>
        item.setAttribute('aria-selected', String(item.dataset.filter === activeFilter)),
      );
      paint();
    });
  });

  $('#recordSearch')?.addEventListener('input', (event) => {
    keyword = event.target.value;
    paint();
  });

  function wireRowActions() {
    $$('[data-reverse]', body).forEach((button) => {
      button.addEventListener('click', async () => {
        const tag = button.dataset.reverse;
        const ok = await confirmDialog({
          title: '逆转输赢',
          text: `把 ${esc(tag)} 本轮的胜负反过来，双方积分同步修正，后续轮次积分基准一并平移。`,
          confirmText: '确认逆转',
          danger: true,
        });
        if (!ok) return;
        button.disabled = true;
        try {
          await http.post('/record/opposite/', { tag, time_offset: 0 });
          toast('已逆转', 'ok');
          await load();
        } catch (error) {
          button.disabled = false;
          toast(error.message, 'err');
        }
      });
    });

    $$('[data-remove]', body).forEach((button) => {
      button.addEventListener('click', async () => {
        const tag = button.dataset.remove;
        const ok = await confirmDialog({
          title: '删除本轮登记',
          text: `删除 ${esc(tag)} 本轮登记并回滚积分；存在积分修正时后端会拒绝，需要先撤销修正。`,
          confirmText: '确认删除',
          danger: true,
        });
        if (!ok) return;
        button.disabled = true;
        try {
          await http.post('/record/delete/', { tag });
          toast('已删除', 'ok');
          await load();
        } catch (error) {
          button.disabled = false;
          toast(error.message, 'err');
        }
      });
    });
  }

  await load();
}

function renderNowTable(rows) {
  return `<div class="table-wrap">
    <table class="table">
      <thead>
        <tr>
          <th>我方</th>
          <th>对手</th>
          <th>状态</th>
          <th>结果</th>
          <th>轮次</th>
          <th style="text-align:right">操作</th>
        </tr>
      </thead>
      <tbody>
        ${rows
          .map((row) => {
            const opponent = row.opponent_clan;
            return `<tr>
              <td data-label="我方">
                <div class="cell-strong">${esc(row.my_clan?.name || '—')}</div>
                <div class="cell-tag">${esc(row.tag || '')}</div>
              </td>
              <td data-label="对手">
                <div class="cell-strong">${esc(opponent?.name || '—')}</div>
                <div class="cell-tag">${esc(opponent?.tag || '')}</div>
              </td>
              <td data-label="状态">${stateChip(row.state)}</td>
              <td data-label="结果">${resultWithReverse(row.result, row.reverse_count)}</td>
              <td class="cell-tag" data-label="轮次">${esc(row.time_id ?? '—')}</td>
              <td class="cell-actions">
                ${
                  can(PERM.SCORE)
                    ? `<button class="btn btn--sm" type="button" data-reverse="${esc(row.tag)}">逆转</button>`
                    : ''
                }
                ${
                  can(PERM.DELETE_RECORD)
                    ? `<button class="btn btn--sm btn--danger" type="button" data-remove="${esc(row.tag)}">删除</button>`
                    : ''
                }
                ${!can(PERM.SCORE) && !can(PERM.DELETE_RECORD) ? '<span class="muted">—</span>' : ''}
              </td>
            </tr>`;
          })
          .join('')}
      </tbody>
    </table>
  </div>`;
}

function renderHistoryTable(rows) {
  return `<div class="table-wrap">
    <table class="table">
      <thead>
        <tr>
          <th>轮次</th>
          <th>对手</th>
          <th>状态</th>
          <th>结果</th>
          <th>对比方式</th>
          <th style="text-align:right">积分前</th>
          <th>登记日期</th>
        </tr>
      </thead>
      <tbody>
        ${rows
          .map((row) => {
            const opponent = row.opponent_clan;
            return `<tr>
              <td class="cell-tag" data-label="轮次">${esc(row.time ?? '—')}</td>
              <td data-label="对手">
                <div class="cell-strong">${esc(opponent?.name || '—')}</div>
                <div class="cell-tag">${esc(opponent?.tag || '')}</div>
              </td>
              <td data-label="状态">${stateChip(row.state)}</td>
              <td data-label="结果">${resultWithReverse(row.result, row.reverse_count)}</td>
              <td data-label="对比">${esc(row.method || '—')}</td>
              <td class="cell-num" data-label="积分前">${fmtInt(row.historical_score)}</td>
              <td class="cell-tag" data-label="日期">${esc(row.create_time || '—')}</td>
            </tr>`;
          })
          .join('')}
      </tbody>
    </table>
  </div>`;
}
