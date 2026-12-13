/* rust-scada 前端：原生 JS + WebSocket + Canvas，无构建、可离线部署 */
(() => {
  "use strict";

  const state = {
    ws: null,
    snapshot: null,
    selected: "motor_temp",
    history: {}, // tag_id -> [{ts, value}]
    maxLocalPoints: 900,
    retryTimer: null,
    clockTimer: null,
  };

  const $ = (id) => document.getElementById(id);
  const fmt = (v, d = 1) => (Number.isFinite(v) ? v.toFixed(d) : "--");
  const pad2 = (n) => String(n).padStart(2, "0");
  const timeStr = (ts) => {
    const d = new Date(ts);
    return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
  };

  // ------------------------- 连接 -------------------------
  function connect() {
    if (state.retryTimer) {
      clearTimeout(state.retryTimer);
      state.retryTimer = null;
    }
    const proto = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${proto}://${location.host}/ws`);
    state.ws = ws;

    ws.onopen = () => setConn(true);
    ws.onclose = () => {
      setConn(false);
      state.retryTimer = setTimeout(connect, 2000);
    };
    ws.onerror = () => ws.close();
    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data);
        if (msg.type === "snapshot") applySnapshot(msg);
      } catch (e) {
        console.warn("bad ws message", e);
      }
    };
  }

  function setConn(online) {
    const el = $("conn");
    el.classList.toggle("online", online);
    el.classList.toggle("offline", !online);
    $("conn-text").textContent = online ? "实时连接" : "连接断开，重试中…";
  }

  // ------------------------- 快照处理 -------------------------
  function applySnapshot(snap) {
    state.snapshot = snap;
    switchScenario(snap.site.scenario);
    $("site-name").textContent = `${snap.site.name} · ${snap.site.code}`;
    $("kpi-tags").textContent = snap.stats.total_tags;
    $("kpi-good").textContent = `${snap.stats.good_tags}/${snap.stats.total_tags}`;
    const devices = snap.devices || [];
    const online = devices.filter((d) => d.online).length;
    $("kpi-tags-foot").textContent = devices.length
      ? `${online}/${devices.length} 台设备在线`
      : "采集正常";
    $("kpi-alarms").textContent = snap.stats.active_alarms;
    const activeAlarms = snap.alarms.filter((a) => a.active);
    $("kpi-alarms-foot").textContent = activeAlarms.length
      ? `${activeAlarms[0].name}${activeAlarms.length > 1 ? ` 等 ${activeAlarms.length} 条` : ""}`
      : "无活跃报警";
    $("kpi-history").textContent = Number(snap.stats.history_points || 0).toLocaleString("zh-CN");
    $("kpi-uptime").textContent = formatUptime(snap.stats.uptime_sec);
    document.querySelector(".alert-kpi").classList.toggle("has-alarm", snap.stats.active_alarms > 0);

    const tags = Object.fromEntries(snap.tags.map((t) => [t.id, t]));
    updateProcess(tags);
    renderAlarms(snap.alarms);
    pushHistory(snap.tags, snap.ts);
    renderTabs(snap.tags);
    drawTrend();

    const footer = $("footer-info");
    if (footer) {
      const protoMap = { modbus_tcp: "Modbus TCP", opcua: "OPC UA", s7: "Siemens S7" };
      const protos = [...new Set(devices.map((d) => protoMap[d.protocol] || d.protocol))];
      const protoText = protos.length ? protos.join(" / ") : "Modbus TCP";
      const histText = snap.stats.historian === "postgres" ? "PostgreSQL" : "SQLite";
      footer.textContent = `rust-scada · ${protoText} → Tag 引擎 → ${histText} → WebSocket → Web 大屏`;
    }
    $("last-update").textContent = `最后更新 ${timeStr(snap.ts)} · 采集${snap.stats.collector_online ? "在线" : "离线"}`;
  }

  function formatUptime(sec) {
    sec = Math.max(0, sec | 0);
    const h = Math.floor(sec / 3600);
    const m = Math.floor((sec % 3600) / 60);
    const s = sec % 60;
    return `${pad2(h)}:${pad2(m)}:${pad2(s)}`;
  }

  // ------------------------- 工艺画面 -------------------------
  const SCENARIO_LABEL = {
    water: "P&ID · 水处理站",
    pv_microgrid: "微电网 · 光储柴",
    greenhouse: "农业 · 智慧大棚",
    factory: "工业 · 制造产线",
  };

  function switchScenario(scenario) {
    const known = Object.keys(SCENARIO_LABEL);
    const target = known.includes(scenario) ? scenario : "water";
    state.scenario = target;
    document.querySelectorAll(".process-svg").forEach((svg) => {
      svg.classList.toggle("active", svg.getAttribute("data-scenario") === target);
    });
    const label = document.querySelector(".process-panel .panel-tag");
    if (label) label.textContent = SCENARIO_LABEL[target];
  }

  /** 通用数值绑定：任何场景的 SVG 里给元素加 data-tag 即可自动显示点位值。 */
  function updateBoundTags(tags) {
    document.querySelectorAll(".process-svg.active [data-tag]").forEach((el) => {
      const tag = tags[el.getAttribute("data-tag")];
      if (!tag) return;
      const d = el.getAttribute("data-decimals");
      const decimals = d !== null ? Number(d) : tag.decimals;
      const suffix = el.getAttribute("data-suffix");
      const unit = suffix !== null ? suffix : tag.unit ? ` ${tag.unit}` : "";
      el.textContent = `${fmt(tag.value, decimals)}${unit}`;
      el.classList.toggle("bad", tag.quality !== "GOOD");
    });
  }

  function updateProcess(tags) {
    updateBoundTags(tags);
    markFlowState(tags);
    if (state.scenario !== "water") {
      updateScenarioSpecial(tags);
      return;
    }

    const num = (id, d = 1) => (tags[id] ? Number(tags[id].value).toFixed(d) : "--");

    const level = tags.tank_level ? clamp(tags.tank_level.value, 0, 100) : 0;
    const maxH = 228;
    const h = Math.round((maxH * level) / 100);
    const liquid = $("liquid-left");
    liquid.setAttribute("height", String(Math.max(2, h)));
    liquid.setAttribute("y", String(354 - Math.max(2, h)));
    $("val-tank-level").textContent = `${num("tank_level", 1)}%`;

    // 清水池没有独立液位点位，用出水流量/压力做一个稳定的示意液位
    const rightLevel = tags.discharge_pressure
      ? clamp(45 + (tags.discharge_pressure.value - 0.4) * 300, 20, 90)
      : 55;
    const rh = Math.round((maxH * rightLevel) / 100);
    const liquidR = $("liquid-right");
    liquidR.setAttribute("height", String(Math.max(2, rh)));
    liquidR.setAttribute("y", String(354 - Math.max(2, rh)));

    $("val-inflow").textContent = `${num("inflow", 1)} m³/h`;
    $("val-outflow").textContent = `${num("outflow", 1)} m³/h`;
    $("val-pressure").textContent = `${num("pressure", 2)} MPa`;
    $("val-ph").textContent = num("ph", 2);
    $("val-pump1").textContent = `${num("pump1_current", 1)} A · ${num("motor_temp", 1)} °C`;
    $("val-pump2").textContent = `${num("pump2_current", 1)} A`;

    const p1 = $("pump1-rotor");
    const p2 = $("pump2-rotor");
    const speed1 = tags.pump1_speed ? tags.pump1_speed.value : 1470;
    const speed2 = tags.pump2_speed ? tags.pump2_speed.value : 1465;
    const p1Online = tags.pump1_speed?.quality === "GOOD" && tags.pump1_current?.quality === "GOOD";
    const p2Online = tags.pump2_speed?.quality === "GOOD" && tags.pump2_current?.quality === "GOOD";
    p1.style.animationDuration = `${clamp(1800 / Math.max(1, speed1), 0.45, 2.2)}s`;
    p2.style.animationDuration = `${clamp(1800 / Math.max(1, speed2), 0.45, 2.2)}s`;
    p1.style.animationPlayState = p1Online ? "running" : "paused";
    p2.style.animationPlayState = p2Online ? "running" : "paused";

    // 泵体告警色由服务端报警快照驱动，避免前端写死阈值与配置脱节。
    const pumpAlarm = highestAlarm("motor_temp") || highestAlarm("pump1_current");
    const alarmColor = pumpAlarm
      ? pumpAlarm.level === "critical"
        ? "#f87171"
        : pumpAlarm.level === "warning"
        ? "#fb923c"
        : "#38bdf8"
      : "#2b6b82";
    $("pump1-body").style.stroke = alarmColor;
    $("pump1-body").style.filter = pumpAlarm
      ? `drop-shadow(0 0 8px ${alarmColor}88)`
      : "none";

    const tempChip = $("motor-temp-chip");
    if (tempChip) {
      const tempAlarm = highestAlarm("motor_temp");
      tempChip.classList.toggle("warn", tempAlarm?.level === "warning");
      tempChip.classList.toggle("critical", tempAlarm?.level === "critical");
    }
  }

  function highestAlarm(tagId) {
    const alarms = state.snapshot?.alarms || [];
    return (
      alarms
        .filter((a) => a.tag_id === tagId && a.active)
        .sort((a, b) => (levelOrder[a.level] ?? 9) - (levelOrder[b.level] ?? 9))[0] || null
    );
  }

  function markFlowState(tags) {
    const svg = document.querySelector(".process-svg.active");
    if (!svg) return;
    const anyBad = Object.values(tags).some((t) => t.quality !== "GOOD");
    svg.classList.toggle("flow-paused", anyBad);
  }

  function clamp(v, lo, hi) {
    return Math.min(hi, Math.max(lo, Number(v) || 0));
  }

  function updateScenarioSpecial(tags) {
    if (state.scenario === "pv_microgrid" && tags.battery_soc) {
      const w = Math.round((138 * clamp(tags.battery_soc.value, 0, 100)) / 100);
      const fill = document.getElementById("pv-soc-fill");
      if (fill) {
        fill.setAttribute("width", String(Math.max(2, w)));
      }
    }
    if (state.scenario === "greenhouse" && tags.fan_speed) {
      const rotor = document.getElementById("gh-fan-rotor");
      if (rotor) {
        rotor.style.animationDuration = `${clamp(1800 / Math.max(1, tags.fan_speed.value), 0.45, 2.2)}s`;
      }
    }
  }

  // ------------------------- 报警 -------------------------
  const levelText = { critical: "CRITICAL", warning: "WARNING", info: "INFO" };
  const levelOrder = { critical: 0, warning: 1, info: 2 };

  function renderAlarms(alarms) {
    const list = $("alarm-list");
    const visible = alarms
      .filter((a) => a.active || a.state === "cleared_unacked")
      .sort(
        (a, b) =>
          Number(b.active) - Number(a.active) ||
          (levelOrder[a.level] ?? 9) - (levelOrder[b.level] ?? 9) ||
          b.last_change - a.last_change
      );

    const activeCount = alarms.filter((a) => a.active).length;
    const badge = $("alarm-count");
    badge.textContent = String(activeCount);
    badge.classList.toggle("has-alarm", activeCount > 0);

    if (!visible.length) {
      list.innerHTML = '<div class="alarm-empty">✓ 暂无活跃报警，系统运行正常</div>';
      return;
    }

    list.innerHTML = visible
      .map((a) => {
        const level = a.level || "warning";
        const canAck = a.state === "active_unacked" || a.state === "cleared_unacked";
        const stateText =
          a.state === "active_unacked"
            ? "未确认"
            : a.state === "active_acked"
            ? "已确认"
            : "已恢复(待确认)";
        const btn = canAck
          ? `<button class="alarm-btn" data-ack="${escapeHtml(a.id)}">确认</button>`
          : `<span class="alarm-state">${stateText}</span>`;
        const extraClass = a.state === "cleared_unacked" ? " cleared_unacked" : "";
        const prefix = a.state === "cleared_unacked" ? "[已恢复] " : "";
        return `
          <div class="alarm-item ${level}${extraClass}">
            <div class="alarm-top">
              <span class="alarm-name">${prefix}${escapeHtml(a.name)}</span>
              <span class="alarm-level ${level}">${levelText[level] || level}</span>
            </div>
            <div class="alarm-msg">${escapeHtml(a.message || "")}</div>
            <div class="alarm-bottom">
              <span class="alarm-time">${a.active_since ? timeStr(a.active_since) : timeStr(a.last_change)}</span>
              ${btn}
            </div>
          </div>`;
      })
      .join("");

    list.querySelectorAll("[data-ack]").forEach((btn) => {
      btn.addEventListener("click", () => ackAlarm(btn.getAttribute("data-ack"), btn));
    });
  }

  async function ackAlarm(id, btn) {
    if (btn) btn.disabled = true;
    try {
      const res = await fetch(`/api/alarms/${encodeURIComponent(id)}/ack`, { method: "POST" });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      await initialLoad();
    } catch (e) {
      console.warn("ack failed", e);
      if (btn) {
        btn.disabled = false;
        btn.textContent = "重试";
      }
    }
  }

  function escapeHtml(s) {
    return String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  }

  // ------------------------- 趋势 -------------------------
  function pushHistory(tags, ts) {
    for (const t of tags) {
      if (t.quality !== "GOOD") continue;
      const arr = state.history[t.id] || (state.history[t.id] = []);
      if (arr.length && arr[arr.length - 1].ts === ts) continue;
      arr.push({ ts, value: Number(t.value) });
      if (arr.length > state.maxLocalPoints) arr.splice(0, arr.length - state.maxLocalPoints);
    }
  }

  let tabsBuiltFor = "";
  function renderTabs(tags) {
    if (!tags.some((t) => t.id === state.selected) && tags.length) {
      state.selected = tags[0].id;
    }
    const signature = tags.map((t) => t.id).join("|");
    if (signature === tabsBuiltFor) return;
    tabsBuiltFor = signature;
    const box = $("trend-tabs");
    box.innerHTML = tags
      .map(
        (t) =>
          `<button class="tab ${t.id === state.selected ? "active" : ""}" data-tag="${escapeHtml(t.id)}">${escapeHtml(t.name)}</button>`
      )
      .join("");
    box.querySelectorAll("[data-tag]").forEach((btn) => {
      btn.addEventListener("click", () => selectTag(btn.getAttribute("data-tag")));
    });
    // 首次渲染就拉取当前选中点位的历史，打开页面即可看到最近 5 分钟曲线。
    selectTag(state.selected, true);
  }

  async function selectTag(id, fetchHistory = true) {
    state.selected = id;
    document.querySelectorAll(".tab").forEach((b) => b.classList.toggle("active", b.getAttribute("data-tag") === id));
    const tag = state.snapshot?.tags.find((t) => t.id === id);
    $("trend-title").textContent = tag ? `${tag.name}（${tag.unit || "-"}）` : id;
    if (fetchHistory) {
      try {
        const res = await fetch(`/api/history/${encodeURIComponent(id)}?limit=400`);
        if (res.ok) {
          const data = await res.json();
          if (Array.isArray(data.samples)) {
            const samples = data.samples.map((s) => ({ ts: s.ts, value: s.value }));
            const lastFetched = samples.length ? samples[samples.length - 1].ts : 0;
            const existing = state.history[id] || [];
            // 保留 WebSocket 在请求期间刚收到的新点，避免切换标签时丢实时数据。
            const newer = existing.filter((p) => p.ts > lastFetched);
            state.history[id] = samples.concat(newer);
          }
        }
      } catch (e) {
        console.warn("history fetch failed", e);
      }
    }
    drawTrend();
  }

  function drawTrend() {
    const canvas = $("trend");
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const targetW = Math.max(1, Math.floor(rect.width * dpr));
    const targetH = Math.max(1, Math.floor(rect.height * dpr));
    // 只有尺寸变化时才重分配 Canvas，避免每秒触发显存重分配。
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }
    const ctx = canvas.getContext("2d");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const w = rect.width;
    const h = rect.height;
    const pad = { l: 48, r: 16, t: 14, b: 24 };
    const plotW = w - pad.l - pad.r;
    const plotH = h - pad.t - pad.b;

    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = "#0a1118";
    ctx.fillRect(0, 0, w, h);

    const data = state.history[state.selected] || [];
    const tag = state.snapshot?.tags.find((t) => t.id === state.selected);

    // Y 轴范围
    let min = Infinity;
    let max = -Infinity;
    for (const p of data) {
      if (p.value < min) min = p.value;
      if (p.value > max) max = p.value;
    }
    // 把该点位的报警阈值纳入显示范围
    const rules = (state.snapshot?.alarms || []).filter((a) => a.tag_id === state.selected);
    for (const r of rules) {
      if (r.threshold < min) min = r.threshold;
      if (r.threshold > max) max = r.threshold;
    }
    if (!Number.isFinite(min) || !Number.isFinite(max)) {
      min = 0;
      max = 100;
    }
    if (max - min < 1e-9) {
      min -= 1;
      max += 1;
    }
    const span = max - min;
    min -= span * 0.12;
    max += span * 0.12;

    // 网格
    ctx.strokeStyle = "#16222e";
    ctx.lineWidth = 1;
    ctx.fillStyle = "#5f778a";
    ctx.font = "10px 'SF Mono', Menlo, monospace";
    ctx.textAlign = "right";
    for (let i = 0; i <= 4; i++) {
      const y = pad.t + (plotH * i) / 4;
      ctx.beginPath();
      ctx.moveTo(pad.l, y);
      ctx.lineTo(w - pad.r, y);
      ctx.stroke();
      const val = max - ((max - min) * i) / 4;
      ctx.fillText(val.toFixed(Math.abs(val) >= 100 ? 0 : 2), pad.l - 8, y + 3);
    }

    // X 轴时间标签
    ctx.textAlign = "center";
    const tMax = data.length ? data[data.length - 1].ts : Date.now();
    const tMin = data.length ? data[0].ts : tMax - 300000;
    for (let i = 0; i <= 4; i++) {
      const x = pad.l + (plotW * i) / 4;
      const ts = tMin + ((tMax - tMin) * i) / 4;
      ctx.fillText(timeStr(ts), x, h - 8);
    }

    if (!data.length) {
      ctx.fillStyle = "#5f778a";
      ctx.textAlign = "center";
      ctx.font = "12px system-ui";
      ctx.fillText("等待历史数据…", w / 2, h / 2);
      return;
    }

    const xOf = (ts) => pad.l + ((ts - tMin) / Math.max(1, tMax - tMin)) * plotW;
    const yOf = (v) => pad.t + ((max - v) / (max - min)) * plotH;

    // 阈值线
    for (const r of rules) {
      const y = yOf(r.threshold);
      ctx.save();
      ctx.setLineDash([5, 5]);
      ctx.strokeStyle = "rgba(251, 146, 60, 0.65)";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(pad.l, y);
      ctx.lineTo(w - pad.r, y);
      ctx.stroke();
      ctx.restore();
      ctx.fillStyle = "rgba(251, 146, 60, 0.85)";
      ctx.textAlign = "left";
      const labelY = Math.min(pad.t + plotH - 4, Math.max(pad.t + 12, y - 4));
      ctx.fillText(`阈值 ${r.threshold}`, pad.l + 4, labelY);
    }

    // 曲线 + 渐变填充
    const gradient = ctx.createLinearGradient(0, pad.t, 0, pad.t + plotH);
    gradient.addColorStop(0, "rgba(34, 211, 238, 0.28)");
    gradient.addColorStop(1, "rgba(34, 211, 238, 0.01)");

    ctx.beginPath();
    data.forEach((p, i) => {
      const x = xOf(p.ts);
      const y = yOf(p.value);
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.strokeStyle = "#22d3ee";
    ctx.lineWidth = 1.8;
    ctx.stroke();

    ctx.lineTo(xOf(data[data.length - 1].ts), pad.t + plotH);
    ctx.lineTo(xOf(data[0].ts), pad.t + plotH);
    ctx.closePath();
    ctx.fillStyle = gradient;
    ctx.fill();

    // 当前值
    if (tag) {
      ctx.fillStyle = "#dffaff";
      ctx.textAlign = "right";
      ctx.font = "600 22px 'SF Mono', Menlo, monospace";
      ctx.fillText(`${fmt(tag.value, tag.decimals)} ${tag.unit || ""}`, w - pad.r - 4, pad.t + 18);
    }
  }

  // ------------------------- 启动 -------------------------
  function startClock() {
    const tick = () => {
      const d = new Date();
      $("clock").textContent = `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
    };
    tick();
    state.clockTimer = setInterval(tick, 1000);
  }

  async function initialLoad() {
    try {
      const res = await fetch("/api/snapshot");
      if (res.ok) applySnapshot(await res.json());
    } catch (e) {
      console.warn("initial snapshot failed", e);
    }
  }

  window.addEventListener("resize", () => drawTrend());
  window.addEventListener("DOMContentLoaded", () => {
    startClock();
    initialLoad();
    connect();
  });
})();