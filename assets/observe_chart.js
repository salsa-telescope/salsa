function get_telescope_from_location() {
  const path_parts = window.location.pathname.split('/')
  // Loop to one less to allow picking an item one ahead of i.
  for (let i = 0; i < path_parts.length - 1; i++) {
    if (path_parts[i] == "observe") return path_parts[i + 1];
  }
  throw Error("Failed to find a telescope from the URL path");
}

// Translated label lookup; the layout injects window.CHART_I18N and the
// English literal is the fallback so the chart also works standalone.
function ct(key, fallback) {
  return (window.CHART_I18N && window.CHART_I18N[key]) || fallback;
}

(function () {
  const C = 299792458; // m/s
  const F_REST = 1420405751.77; // Hz, same value as the server's CSV export

  const width = 576;
  const height = 432;
  const margin = 50;

  let vlsrCorrection = null;
  let showVlsr = false;
  let showLog = false;
  let latestData = null; // store raw frequency (Hz) data

  // CSV export is only offered for a finished spectrum whose integration this
  // page watched. The VLSR correction is for the target at the moment it is
  // sent, so after a page reload it may not belong to the spectrum still on
  // screen.
  let sawIntegration = false;
  let stopped = false;
  let frameSinceStop = false;
  let integrationSecs = 0;

  function freqToVlsr(freqHz) {
    return (C * (F_REST - freqHz) / F_REST + vlsrCorrection) / 1000;
  }

  const x = d3
    .scaleLinear()
    .domain([0, 100]) // These values will be replaced.
    .range([margin, width - margin]);
  let y = d3
    .scaleLinear()
    .domain([0, 20]) // These values are completely arbitrary.
    .range([height - margin, margin]);
  const svg = d3
    .create("svg")
    .attr("id", "measurement")
    .attr("width", width)
    .attr("height", height)
    .attr("viewBox", [0, 0, width, height])
    .attr("style", "max-width: 100%; height: auto; height: intrinsic;");
  const line = d3
    .line()
    .x((d) => x(d.x))
    .y((d) => y(d.y));
  // x-axis
  const xAxis = svg
    .append("g")
    .attr("transform", `translate(0,${height - margin})`)
    .call(
      d3
        .axisBottom(x)
        .ticks(width / 160)
        .tickSizeOuter(0),
    );
  // x-axis label
  const xLabel = svg
    .append("text")
    .attr("x", width / 2)
    .attr("y", height - 10)
    .attr("text-anchor", "middle")
    .attr("font-size", "13px")
    .text(ct("frequency", "Frequency (MHz)"));
  // chart title (integration time)
  const chartTitle = svg
    .append("text")
    .attr("x", width / 2)
    .attr("y", margin / 2)
    .attr("text-anchor", "middle")
    .attr("font-size", "12px")
    .attr("fill", "#6b7280");
  // y-axis
  const yTickFormat = d3.format(".3~r");
  const yAxis = svg
    .append("g")
    .attr("transform", `translate(${margin},0)`)
    .call(d3.axisLeft(y).ticks(height / 80).tickFormat(yTickFormat));

  // y-axis label
  svg
    .append("text")
    .attr("transform", `rotate(-90)`)
    .attr("x", -(height / 2))
    .attr("y", 15)
    .attr("text-anchor", "middle")
    .attr("font-size", "15px")
    .attr("fill", "black")
    .text(ct("amplitude", "Amplitude"));
  svg
    .append("path")
    .attr("class", "line")
    .attr("fill", "none")
    .attr("stroke", "steelblue")
    .attr("stroke-width", 1.5);
  // Insert SVG before the toggle button so the button appears below the chart
  const chartContainer = document.currentScript.parentElement;
  const toggleBtn = document.getElementById("observe-axis-toggle");
  if (toggleBtn) {
    chartContainer.insertBefore(svg.node(), toggleBtn);
  } else {
    chartContainer.appendChild(svg.node());
  }
  // Tooltip for displaying coordinates
  const tooltip = svg.append("text")
        .attr("id", "tooltip")
        .attr("x", width - margin)
        .attr("y", margin)
        .attr("text-anchor", "end")
        .attr("alignment-baseline", "hanging")
        .attr("font-size", "12px")
        .attr("fill", "black");

  // Transparent rect for capturing mouse movement
  svg.append("rect")
    .attr("width", width - 2 * margin)
    .attr("height", height - 2 * margin)
    .attr("x", margin)
    .attr("y", margin)
    .style("fill", "none")
    .style("pointer-events", "all")
    .on("mousemove", function (event) {
      const [mouseX, mouseY] = d3.pointer(event);
      const xValue = x.invert(mouseX).toFixed(2);
      const yValue = y.invert(mouseY).toFixed(2);
      const xUnit = showVlsr ? "km/s" : "MHz";
      tooltip.text(`X: ${xValue} ${xUnit}, Y: ${yValue}`);
    })
    .on("mouseout", function () {
      tooltip.text("");
    });

  function getDisplayData(rawData) {
    if (showVlsr && vlsrCorrection !== null) {
      return rawData.map((d) => ({
        x: freqToVlsr(d.freqHz),
        y: d.y,
      }));
    }
    return rawData.map((d) => ({
      x: d.freqHz / 1e6,
      y: d.y,
    }));
  }

  function updateChart() {
    if (!latestData) return;
    const data = getDisplayData(latestData);
    if (showLog) {
      const yMax = d3.max(data, (d) => d.y);
      const yFloor = Math.max(yMax * 1e-4, 1e-6);
      const clipped = data.map((d) => ({ x: d.x, y: Math.max(d.y, yFloor) }));
      y = d3.scaleLog().domain([yFloor, yMax]).range([height - margin, margin]).clamp(true);
      yAxis.call(d3.axisLeft(y).ticks(6, ".2~e"));
      svg.select(".line").datum(clipped).attr("d", d3.line().x((d) => x(d.x)).y((d) => y(d.y)));
    } else {
      const yRange = d3.extent(data, (d) => d.y);
      const padding = (yRange[1] - yRange[0]) * 0.05;
      y = d3.scaleLinear().domain([yRange[0] - padding, yRange[1] + padding]).range([height - margin, margin]).nice();
      yAxis.call(d3.axisLeft(y).ticks(height / 80).tickFormat(yTickFormat));
      svg.select(".line").datum(data).attr("d", d3.line().x((d) => x(d.x)).y((d) => y(d.y)));
    }
    const xRange = d3.extent(data, (d) => d.x);
    x.domain(xRange);
    xAxis.call(d3.axisBottom(x));
    xLabel.text(showVlsr ? ct("vlsr", "VLSR (km/s)") : ct("frequency", "Frequency (MHz)"));

    // Update power level: average of center 50% of spectrum
    const n = latestData.length;
    const lo = Math.floor(n * 0.25);
    const hi = Math.ceil(n * 0.75);
    const center = latestData.slice(lo, hi);
    window.observePowerLevel = center.reduce((s, d) => s + d.y, 0) / center.length;
  }

  window.setChartTitle = function(text) {
    chartTitle.text(text);
  };

  // Expose toggle functions for the buttons
  window.toggleObserveYScale = function () {
    showLog = !showLog;
    const btn = document.getElementById("observe-yscale-toggle");
    if (btn) btn.textContent = showLog ? ct("linearScale", "Linear scale") : ct("logScale", "Log scale");
    updateChart();
  };

  window.setObserveLogScale = function (log) {
    showLog = log;
    const btn = document.getElementById("observe-yscale-toggle");
    if (btn) btn.textContent = showLog ? ct("linearScale", "Linear scale") : ct("logScale", "Log scale");
    updateChart();
  };

  window.toggleObserveAxis = function () {
    if (vlsrCorrection === null) return;
    showVlsr = !showVlsr;
    const btn = document.getElementById("observe-axis-toggle");
    if (btn) btn.textContent = showVlsr ? ct("showFrequency", "Show frequency") : ct("showVlsr", "Show VLSR");
    updateChart();
  };

  function updateExportButton() {
    const btn = document.getElementById("observe-save-csv");
    if (btn) btn.disabled = !(sawIntegration && stopped && frameSinceStop && integrationSecs > 0);
  }

  // Called by the observe page on every status update. `busy` also covers the
  // gaps in a repeat series and a Begin press the telescope has yet to report.
  window.setObserveExportState = function ({ measuring, busy, secs }) {
    if (measuring) sawIntegration = true;
    // The chart can lag the telescope by a second, so wait for one more frame
    // after the stop to be sure the final spectrum is the one exported.
    if (busy) frameSinceStop = false;
    stopped = !busy;
    integrationSecs = secs;
    updateExportButton();
  };

  // Same columns as the archive's CSV (get_observation_csv), so files from
  // either place work in the same scripts and spreadsheets.
  window.saveObserveCsv = function () {
    if (!latestData) return;
    const telescope = get_telescope_from_location();
    const now = new Date().toISOString().slice(0, 19);
    const hasVlsr = vlsrCorrection !== null;
    const columns = hasVlsr ? "frequency_hz,amplitude,vlsr_mps" : "frequency_hz,amplitude";
    const lines = [
      "# Origin: SALSA",
      `# Telescope: ${telescope}`,
      `# Saved: ${now}+00:00`,
      `# Integration time: ${integrationSecs} s`,
      hasVlsr
        ? `# VLSR correction: ${vlsrCorrection.toFixed(2)} m/s`
        : "# VLSR correction: not available",
      `# Columns: ${columns}`,
      columns,
    ];
    for (const d of latestData) {
      const row = `${d.freqHz},${d.y}`;
      lines.push(hasVlsr ? `${row},${(freqToVlsr(d.freqHz) * 1000).toFixed(4)}` : row);
    }
    const url = URL.createObjectURL(
      new Blob([lines.join("\n") + "\n"], { type: "text/csv;charset=utf-8" }),
    );
    const a = document.createElement("a");
    a.href = url;
    a.download = `SALSA-${telescope}-${now.replace(/[-:]/g, "")}.csv`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  function connectSpectrumSocket() {
    if (window.spectrumSocket) {
      window.spectrumSocket.close();
    }
    let receivedMetadata = false;
    window.spectrumSocket = new WebSocket(`/telescope/${get_telescope_from_location()}/spectrum`);
    window.spectrumSocket.onmessage = async (event) => {
      // Text messages are JSON metadata: one on connecting, then one at the
      // start of each integration. Binary messages are spectra.
      if (typeof event.data === "string") {
        const hadVlsr = vlsrCorrection !== null;
        vlsrCorrection = JSON.parse(event.data).vlsr_correction_mps;
        // Keep the axis the observer chose, unless VLSR came or went.
        if (receivedMetadata && hadVlsr === (vlsrCorrection !== null)) return;
        receivedMetadata = true;
        const btn = document.getElementById("observe-axis-toggle");
        if (vlsrCorrection !== null) {
          showVlsr = true;
          if (btn) {
            btn.style.display = "";
            btn.textContent = ct("showFrequency", "Show frequency");
          }
        } else {
          showVlsr = false;
          if (btn) btn.style.display = "none";
        }
        return;
      }

    let dataView = new DataView(await event.data.arrayBuffer());
    latestData = [];
    // The data is interleaved (freq, spectrum).
    for (let i = 0; i < dataView.byteLength; i += 16) {
      latestData.push({
        freqHz: dataView.getFloat64(i, true),
        y: dataView.getFloat64(i + 8, true),
      });
    }
      updateChart();
      if (stopped) frameSinceStop = true;
      updateExportButton();
    };
  }

  window.reconnectSpectrumSocket = connectSpectrumSocket;
  connectSpectrumSocket();
})();
