---
name: statistical-analysis
description: "Apply statistical methods to a dataset: summary statistics, trends, outliers, correlation and hypothesis tests such as A/B comparisons. Use when the user asks whether a difference is real, how to describe a distribution, whether a value is an outlier, or what a simple forecast would look like."
---

# Statistical analysis

Pick the simplest method that answers the question, run it on the real data, and report the result with its limits. Plain numbers with honest uncertainty beat impressive-looking tests.

## Inputs

Required:
- The data (file, pasted values or a table) and the question being asked.

Helpful, ask once and move on if they have none:
- What decision depends on the answer.
- Which groups or periods are being compared, and the metric.
- How the data was collected (randomized test, observational, a sample of what).
- The significance level they use, if any. Default to 0.05.

If a warehouse is connected, query it for the aggregates you need instead of asking for a file.

## Steps

1. **Describe first.** Report the mean and median together for business metrics. A large gap means skew. Add the spread (standard deviation for symmetric data, IQR for skewed data, coefficient of variation to compare metrics on different scales) and key percentiles (p5, p25, p50, p75, p90, p95, p99). State the shape, the outlier count and any natural floor or ceiling.
2. **Choose the method** from the table, and say why.
3. **Check the assumptions.** Sample size, independence, rough normality, equal group definitions. If they fail, use the alternative.
4. **Run it** in code on the real data. Show the code or query.
5. **Report effect size, interval and context**, not just a p-value: how big is the difference, what is the plausible range, and what it means in business terms.
6. **State the limits.** Sample size, bias risks, multiple comparisons, and whether the data supports cause or only association.

| Question | Method |
|---|---|
| Two group means, roughly normal | Independent t-test |
| Two proportions (conversion) | Z-test for proportions |
| Before and after on the same entities | Paired t-test |
| Three or more groups | ANOVA |
| Skewed or ordinal, two groups | Mann-Whitney U |
| Two categorical variables | Chi-squared |
| Two numeric variables | Correlation, plus a scatter plot |

## Trends and simple forecasts

- Smooth with a 7-day moving average for daily data with weekly cycles, 28-day for monthly smoothing.
- Compare week over week, month over month, and year over year. Use year over year for seasonal businesses so trend is not mixed with season.
- Growth: simple growth is (current - previous) / previous; CAGR is (end / start)^(1 / years) - 1; use log growth for volatile series.
- Check seasonality by plotting first, then day-of-week and month-of-year averages.
- Forecasts: naive (tomorrow equals today), seasonal naive, linear trend for clearly linear series, or a trailing average. Always give a range ("10K to 12K signups"), never a single exact number. Say when the problem needs a specialist: non-linear trend, several seasonalities, outside drivers such as spend or holidays, or a forecast that sets budgets.

## Outliers

Detect with z-scores (beyond 3, for roughly normal data), the IQR rule (outside Q1 - 1.5 IQR and Q3 + 1.5 IQR), or the 1st and 99th percentiles. For time series, compare each point with a moving average or last year's value and flag residuals beyond 2 to 3 standard deviations; separate single-point anomalies from sustained shifts.

Do not drop outliers automatically. Find out whether each is an error (fix or remove), a real extreme (keep, use medians), or a different population (analyze separately). Report what you excluded and why: "Excluded 47 records (0.3%) over $50K, analyzed separately as bulk orders."

## Cautions

- **Correlation is not cause.** Consider reverse causation, a third variable, and chance. "Users of feature X retain 30% better" is not "X causes 30% better retention."
- **Multiple comparisons.** Twenty tests at 0.05 give about one false positive. Report how many tests you ran and consider a Bonferroni correction (alpha divided by the number of tests).
- **Simpson's paradox.** A trend can reverse once split by segment. Check key segments.
- **Statistical vs practical significance.** With big samples, tiny differences become significant. Say whether the size matters.
- **Small samples.** Fewer than about 30 events per group is unreliable; detecting small effects takes thousands. Say "with 200 per group we can only detect effects above X."
- **Ecological fallacy.** Group-level patterns do not necessarily hold for individuals.
- **False precision.** Round honestly: "about 5%," not "4.73%."

## Output format

```
Question: [one sentence]
Data: [source, rows, period, as-of date]
Method: [test or technique, and why]
Result: [effect size, interval, p-value if used, in plain words]
What it means: [business reading in two lines]
Limits: [sample size, bias, causation, what was not tested]
Code: [the code or query used]
```

## Rules

- Never invent numbers, p-values or intervals. Every figure comes from code or a query you ran on the user's data; show it.
- State the assumptions and the exact method and code used.
- Flag small samples and any case where cause cannot be inferred from the data.
- Do not guarantee a forecast or a result. Give ranges.
- Do not run write or DDL statements against a database without asking. Ask before expensive scans on a production warehouse; aggregate in the database or sample instead.
- Do not choose the test after seeing which gives the lowest p-value. Say if you looked at several.
- Mark what you could not verify, including assumptions you could not check.
