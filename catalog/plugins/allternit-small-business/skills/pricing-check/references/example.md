# Example: priced custom cake order (fictional)

Northwind Bakery, one 8-inch two-layer custom cake, 12 servings. Figures are the owner's, invented for this example. Currency: dollars, before tax.

Inputs
| Item | Figure |
|---|---|
| Ingredients | 14.50 |
| Decoration | 6.00 |
| Box and board | 2.50 |
| Labour | 2.5 h at 18.00 |
| Monthly overheads | 2,400 over 160 billable hours (assumed) |
| Card fee | 2.5% of price |
| Target margin | 40% |

Calculations
- Materials = 14.50 + 6.00 + 2.50 = 23.00
- Labour = 2.5 x 18.00 = 45.00
- Overhead per hour = 2,400 / 160 = 15.00, so 2.5 x 15.00 = 37.50
- Cost before card fee = 23.00 + 45.00 + 37.50 = 105.50
- Price with card fee: cost = 105.50 + 0.025 x price. Margin 40% means price - cost = 0.40 x price, so 0.575 x price = 105.50 and price = 183.48. Rounded up to **185.00**.
- Card fee at 185.00 = 4.63. Full cost = 110.13.
- Profit = 185.00 - 110.13 = 74.87
- Margin = 74.87 / 185.00 = 40.5%. Markup = 74.87 / 110.13 = 68.0% (markup is not margin).
- Deposit if the owner asks for 50%: 92.50, balance 92.50.

What would change this: ingredient cost up 10% (23.00 to 25.30) lowers margin by about 1.2 points; labour time over 3 hours; fewer billable hours than 160.

Question for the owner: is 160 billable hours a month right, or is it lower? A lower number raises overhead per hour.
