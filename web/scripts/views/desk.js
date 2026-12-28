// ============================================================================
// views/desk.js · 指挥台
// 一屏说清三件事：现在第几轮、我还差几条没登、全站这轮什么样。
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
  parseCnTime,
  resultWithReverse,
  splitDuration,
  stateChip,
  toast,
} from '../ui.js';
import { can, loadAllClans, myNormalClans, PERM, session } from '../session.js';

export async function deskView(view, params, ctx) {
  const normal = myNormalClans();

  view.innerHTML = `
    <div class="desk">
      <div class="page-head rise rise-1">
        <div>
          <h1 class="page-title">指挥台</h1>
          <p class="page-sub">${esc(session.account?.name || '未命名身份')} · 身份 ${esc(session.account?.id ?? '—')}</p>
        </div>
        <div class="page-actions">
          <a class="btn btn--primary" href="#/register">去登记</a>
          <a class="btn" href="#/records">本轮记录</a>
        </div>
      </div>
      <div class="desk__top">
        ${renderHero(normal)}
        ${renderMine(normal, [])}
      </div>
      <div class="desk__bottom">
        <section class="panel rise rise-4">
          <header class="panel__head">
            <h2 class="panel__title">我的本轮登记</h2>
            <span class="tag" id="myRecordCount">—</span>
          </header>
          <div id="myRecords" class="panel__body panel__body--flush"></div>
        </section>
        <section class="panel rise rise-5">
          <header class="panel__head">
            <h2 class="panel__title">最近积分修正</h2>
            <span class="tag">最近 10 条</span>
          </header>
          <div id="changes" class="panel__body panel__body--flush"></div>
        </section>
      </div>
    </div>`;

  const [myRecords, changes, allClans] = await Promise.all([
    api('/openid/record/').catch(() => []),
    api('/score/change/').catch(() => []),
    loadAllClans().catch(() => []),
  ]);

  if (!ctx.alive()) return;

  const scoreMap = new Map((allClans || []).map((clan) => [clan.tag, clan.score]));
  $('#myRecords').innerHTML = renderMyRecords(myRecords || []);
  $('#myRecordCount').textContent = `${(myRecords || []).length} 条`;
  $('#changes').innerHTML = renderChanges(changes || []);
  const statMine = $('#statMine');
  if (statMine) statMine.textContent = `${(myRecords || []).length}/${normal.length}`;

  // 我的部落列表补上积分与登记状态
  const byTag = new Map((myRecords || []).map((record) => [record.tag, record]));
  const mineNode = $('#mineList');
  if (mineNode) {
    mineNode.innerHTML = normal
      .map((clan) => renderClanRow(clan, byTag.get(clan.tag), scoreMap.get(clan.tag)))
      .join('');
  }

  wireActions(view, params, ctx);

  // 全站统计单独异步补，避免拖慢首屏
  loadRoundStats();
}

function renderHero(normal) {
  const round = session.round;
  const target = parseCnTime(round?.time);
  let clockLabel = '距开战';
  let clockValue = '—';
  let done = false;

  if (target) {
    if (round.lock) {
      const remain = target - Date.now();
      const parts = splitDuration(remain);
      clockLabel = remain > 0 ? '距开战' : '已过点';
      clockValue = remain > 0 ? parts.clock : '等待开启';
    } else {
      const parts = splitDuration(Date.now() - target);
      clockLabel = '已开战';
      clockValue = parts.days > 0 ? `${parts.days} 天 ${parts.hours} 时` : parts.clock;
      done = true;
    }
  }

  return `
    <section class="warhero rise rise-1">
      <div class="warhero__head">
        <div>
          <div class="eyebrow">当前轮次 / ROUND</div>
          <div class="warhero__id">${round ? esc(round.id) : '—'}</div>
          <div class="warhero__caption">
            ${
              round
                ? `${esc(round.time)} 开战 · ${round.judge ? '高胜' : '低胜'}`
                : '暂无可用轮次，或该身份未绑定正常部落'
            }
          </div>
        </div>
        <div class="page-actions">
          ${round ? chip(round.lock ? '未开启' : '已开启', round.lock ? 'idle' : 'win') : chip('无轮次', 'idle')}
        </div>
      </div>

      <div class="warhero__clock">
        <span class="label">${clockLabel}</span>
        <span class="value ${done ? 'is-done' : ''}">${esc(clockValue)}</span>
      </div>

      <div class="warhero__stats">
        <div class="kpi">
          <span class="kpi__label">我的部落</span>
          <span class="kpi__value">${normal.length}</span>
        </div>
        <div class="kpi">
          <span class="kpi__label">已登记</span>
          <span class="kpi__value" id="statMine">—</span>
        </div>
        <div class="kpi">
          <span class="kpi__label">全站本轮</span>
          <span class="kpi__value" id="statTotal">—</span>
        </div>
        <div class="kpi">
          <span class="kpi__label">异常</span>
          <span class="kpi__value" id="statBad">—</span>
        </div>
      </div>
    </section>`;
}

function renderMine(normal, records) {
  return `
    <section class="panel mine rise rise-2">
      <header class="panel__head">
        <h2 class="panel__title">我的部落</h2>
        <span class="tag">${normal.length} 个正常状态</span>
      </header>
      <div class="mine__list" id="mineList">
        ${
          normal.length
            ? `<div class="panel__body">${'<span class="skeleton" style="display:block;height:46px;margin-bottom:8px"></span>'.repeat(
                normal.length,
              )}</div>`
            : `<div class="panel__body">${emptyState(
                '还没有绑定部落',
                '让该部落的联络员把你的身份号加进去，或请管理员在「部落档案」里添加联络员。',
              )}</div>`
        }
      </div>
    </section>`;
}

function renderClanRow(clan, record, score) {
  const side = record
    ? `${resultWithReverse(record.result, record.reverse_count)}<span class="clanrow__score">${
        record.opponent_clan ? esc(record.opponent_clan.name || record.opponent_clan.tag) : '—'
      }</span>`
    : '<span class="chip chip--idle">未登记</span>';

  return `
    <a class="clanrow" href="#/register?tag=${encodeURIComponent(clan.tag)}">
      <div>
        <div class="clanrow__name">${esc(clan.name || '(未命名)')}</div>
        <div class="clanrow__meta">
          <span class="cell-tag">${esc(clan.tag)}</span>
          ${chip(clan.union, 'idle', false)}
          ${score === undefined ? '' : `<span class="clanrow__score">${fmtInt(score)} 分</span>`}
        </div>
      </div>
      <div class="clanrow__side">${side}</div>
    </a>`;
}

function renderMyRecords(records) {
  if (!records.length) {
    return `<div class="panel__body">${emptyState(
      '本轮还没有登记',
      '选一个自己的部落，把对手标签填进去就完成登记。',
      '<a class="btn btn--primary btn--sm" href="#/register">去登记</a>',
    )}</div>`;
  }

  return `<div class="feed">
    ${records
      .map((record) => {
        const opponent = record.opponent_clan;
        return `<div class="feed__item">
          <span class="feed__tag">${esc(record.tag || '')}</span>
          <div style="min-width:0">
            <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap">
              ${opponent ? `<span class="cell-strong">${esc(opponent.name || opponent.tag)}</span>` : '<span class="muted">无对手</span>'}
              ${stateChip(record.state)}
              ${resultWithReverse(record.result, record.reverse_count)}
            </div>
            <div class="clanrow__meta">
              <span class="cell-tag">${esc(opponent?.tag || '—')}</span>
              <span class="tag">积分前 ${fmtInt(record.historical_score)}</span>
              <span class="tag">对比 ${esc(record.method || '—')}</span>
            </div>
          </div>
          <div class="row" style="gap:6px">
            ${
              can(PERM.SCORE)
                ? `<button class="btn btn--sm" type="button" data-reverse="${esc(record.tag)}">逆转</button>`
                : ''
            }
            ${
              can(PERM.DELETE_RECORD)
                ? `<button class="btn btn--sm btn--danger" type="button" data-remove="${esc(record.tag)}">删除</button>`
                : ''
            }
          </div>
        </div>`;
      })
      .join('')}
  </div>`;
}

function renderChanges(changes) {
  if (!changes.length) {
    return `<div class="panel__body">${emptyState('暂无积分修正', '积分修正会记录在这里，含撤销动作。')}</div>`;
  }
  return `<div class="feed">
    ${changes
      .map(
        (item) => `<div class="feed__item">
          <span class="feed__tag">${esc(item.record?.tag || '—')}</span>
          <div class="cell-strong">${item.score > 0 ? '上调' : '下调'} ${Math.abs(item.score)} 分</div>
          <span class="tag">${esc(String(item.create_time || '').replace('T', ' ').slice(5, 16))}</span>
        </div>`,
      )
      .join('')}
  </div>`;
}

async function loadRoundStats() {
  const totalNode = $('#statTotal');
  const badNode = $('#statBad');
  if (!totalNode) return;

  try {
    const all = await api('/record/now/time/');
    if (!totalNode.isConnected) return;
    totalNode.textContent = fmtInt(all.length);
    const bad = all.filter((item) => ['对手冻结', '寄生虫', '匹配失败'].includes(item.state)).length;
    if (badNode) {
      badNode.textContent = fmtInt(bad);
      badNode.style.color = bad > 0 ? 'var(--lose)' : 'var(--text)';
    }
  } catch {
    if (totalNode.isConnected) totalNode.textContent = '—';
  }
}

function wireActions(view, params, ctx) {
  $$('[data-reverse]', view).forEach((button) => {
    button.addEventListener('click', async () => {
      const tag = button.dataset.reverse;
      const ok = await confirmDialog({
        title: '逆转输赢',
        text: `将 ${esc(tag)} 在<b>当前轮</b>的胜负反过来，并同步修正双方积分与后续轮次的积分基准。`,
        confirmText: '确认逆转',
        danger: true,
      });
      if (!ok) return;
      button.disabled = true;
      try {
        await http.post('/record/opposite/', { tag, time_offset: 0 });
        toast('已逆转', 'ok');
        await deskView(view, params, ctx);
      } catch (error) {
        button.disabled = false;
        toast(error.message, 'err');
      }
    });
  });

  $$('[data-remove]', view).forEach((button) => {
    button.addEventListener('click', async () => {
      const tag = button.dataset.remove;
      const ok = await confirmDialog({
        title: '删除本轮登记',
        text: `删除 ${esc(tag)} 在当前轮的登记，并回滚双方积分。存在积分修正的记录不允许直接删除。`,
        confirmText: '确认删除',
        danger: true,
      });
      if (!ok) return;
      button.disabled = true;
      try {
        await http.post('/record/delete/', { tag });
        toast('已删除', 'ok');
        await deskView(view, params, ctx);
      } catch (error) {
        button.disabled = false;
        toast(error.message, 'err');
      }
    });
  });
}
