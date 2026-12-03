---
name: data-visualization
description: "Choose the right chart for the data and build it in Python (matplotlib, seaborn, plotly), with clear titles, honest axes and accessible color. Use when the user wants a chart, graph or figure, is unsure which chart type fits, or wants an existing chart cleaned up for sharing."
---

# Data visualization

Pick the chart that shows the relationship the reader needs to see, build it from the real data, and label it so it can be read without you. A chart makes one point.

## Inputs

Required:
- The data (file, pasted values, query result or a table in a connected warehouse).
- What the chart should show or answer.

Helpful, ask once and move on if they have none:
- The audience and where it will be used (slide, doc, web page, print).
- Output format: image file, interactive HTML, or code only.
- Brand colors or an existing style to match.

If the question is unclear, propose a chart and say what it shows. Do not stall on style questions.

## Steps

1. **Read the data.** Check columns, types, nulls, date range and row count. Aggregate to the grain the chart needs and say how.
2. **Pick the chart** from the guide below. State the choice and why in one line.
3. **Build it** in code with the setup below. Sort categories by value unless they have a natural order. Use the real numbers only.
4. **Write the title as the finding**, with a subtitle for period, filters and source. Example: "Revenue grew 23% year over year", not "Revenue by month".
5. **Check it** against the accuracy and accessibility lists. Look at the rendered image if you can.
6. **Hand over** the file and the code, with a sentence on what the chart shows and what it does not.

## Chart guide

| Showing | Best chart | Alternatives |
|---|---|---|
| Trend over time | Line | Area, when cumulative or composition matters |
| Comparison across categories | Vertical bar | Horizontal bar for many categories, lollipop |
| Ranking | Horizontal bar | Dot plot, slope chart for two periods |
| Part of a whole | Stacked bar | Treemap, waffle |
| Composition over time | Stacked area | 100% stacked bar |
| Distribution | Histogram | Box plot for groups, violin, strip |
| Relationship of two variables | Scatter | Bubble, with a third variable as size |
| Many variables | Correlation heatmap | Pair plot |
| Geography | Choropleth | Bubble map |
| Flow or stages | Sankey, funnel | |
| Target vs actual | Bullet chart | Gauge, for one KPI only |
| Many KPIs | Small multiples | Separate charts on a dashboard |

Avoid these:
- **Pie and donut charts.** Use only under six slices when the rough share is the point. Prefer bars.
- **3D charts.** They distort and add nothing.
- **Dual axes.** They suggest a link that may not exist. If you must, label both axes clearly.
- **Stacked bars with many segments.** Middle segments are hard to compare. Use grouped bars or small multiples.

## Setup and code

```python
import matplotlib.pyplot as plt
import matplotlib.ticker as mticker
import pandas as pd

plt.rcParams.update({
    "figure.figsize": (10, 6), "figure.dpi": 150, "font.size": 11,
    "axes.titlesize": 14, "axes.titleweight": "bold",
    "axes.spines.top": False, "axes.spines.right": False,
})
BLUE, ORANGE, GREY = "#4C72B0", "#DD8452", "#B8B8B8"   # colorblind-safe pair plus neutral

def fmt_number(x, _=None):
    for limit, suffix in ((1e9, "B"), (1e6, "M"), (1e3, "K")):
        if abs(x) >= limit:
            return f"{x / limit:.1f}{suffix}"
    return f"{x:,.0f}"

# Line chart: trend over time
fig, ax = plt.subplots()
ax.plot(df["date"], df["value"], color=BLUE, linewidth=2)
ax.yaxis.set_major_formatter(mticker.FuncFormatter(fmt_number))
ax.set_title("Insight as the title", loc="left")
ax.set_xlabel("Month"); ax.set_ylabel("Revenue (USD)")
fig.savefig("chart.png", bbox_inches="tight")

# Bar chart: highlight one bar, grey the rest, bars start at zero
d = df.sort_values("value", ascending=True)
fig, ax = plt.subplots()
bars = ax.barh(d["name"], d["value"], color=[ORANGE if n == "Focus" else GREY for n in d["name"]])
ax.bar_label(bars, labels=[fmt_number(v) for v in d["value"]], padding=3)
ax.set_xlim(left=0)
```

Other patterns, in short:
- Histogram: `ax.hist(series, bins=30)` with vertical lines for the mean and median.
- Heatmap: `sns.heatmap(df.pivot(index=..., columns=..., values=...), annot=True, cmap="YlOrRd")`.
- Small multiples: `plt.subplots(nrows, ncols, sharex=True, sharey=True)`, then hide empty axes.
- Interactive: `plotly.express.line` or `scatter` with `hover_data`, saved with `fig.write_html("chart.html")`.

## Design rules

- **Color encodes data.** Use one bright accent for the point of the chart and grey for the rest. Sequential data gets one hue from light to dark; data with a meaningful midpoint gets two hues around a neutral. Use at most 6 to 8 category colors. Avoid red and green as the only pair.
- **Text.** Title states the insight, subtitle gives context, axes are labeled with units, data labels sit on key points only, and notes call out the one thing to see.
- **Layout.** Remove gridlines, borders and fills that carry nothing. Time series are wider than tall (3:1 to 2:1). Leave room around each chart.
- **Accuracy.** Bar charts start at zero. Line charts may use a non-zero baseline if the range matters. Panels that compare share the same scale. Show uncertainty (error bars, intervals) when the data is estimated. Never truncate an axis to make a change look bigger.

## Accessibility

- Do not rely on color alone: add line styles, patterns or direct labels.
- Keep enough contrast with the background, labels at 10 pt or more, titles at 12 pt or more.
- Give alt text that states the key finding, and offer a data table next to the chart.
- Check it still reads in black and white.
- Before sharing: title shows the insight, axes have units, legend does not cover data, source and date range are noted.

## Output format

```
Chart: [type] of [measure] by [dimension]
Why this chart: [one line]
File: [path or link]
What it shows: [one or two sentences, with the real numbers]
Data and filters: [source, period, aggregation]
Caveats: [sample size, missing data, anything not shown]
Code: [the script]
```

## Rules

- Never invent or smooth data to make a chart look better. Plot what the data says, with the row count and period visible.
- State the assumptions, the aggregation and the query or code used.
- Flag small samples, and do not let a chart imply cause when it shows only association.
- Do not write to the user's database or overwrite their files without asking. Save charts as new files.
- Ask before running expensive queries on a production warehouse. Aggregate first and pull only what the chart needs.
- If the data cannot support the chart the user asked for, say so and offer the nearest honest option.
