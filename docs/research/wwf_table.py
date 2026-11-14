import csv, json, sys
owid, ppp, fx, out = sys.argv[1:5]
EURUSD = 1.10   # assumption, Stand 2026-11
CPI = 1.15      # US prices 2021 -> 2025, assumption
med = {}
for r in csv.DictReader(open(owid, encoding='utf-8')):
    code = r['code']; v = r[[k for k in r if k.startswith('median__')][0]]
    if not code or len(code) != 3 or not v: continue
    y = int(r['year'])
    if y < 2010: continue
    if code not in med or y > med[code][1]:
        med[code] = (r['entity'], y, float(v), r.get('owid_region', ''))
def load(p):
    d = {}
    for e in json.load(open(p))[1]:
        if e['value'] is None: continue
        c = e['countryiso3code']; y = int(e['date'])
        if c not in d or y > d[c][0]: d[c] = (y, e['value'])
    return d
P, F = load(ppp), load(fx)
rows = []
for c, (name, y, day, reg) in med.items():
    m = day * 365.25 / 12
    plr = None
    if c in P and c in F and F[c][1]:
        plr = P[c][1] / F[c][1]
    cap10 = 10 * EURUSD / CPI / plr if plr else None          # 10 Capita (=10 EUR nominal) in int-$ 2021
    safe25_eur = 0.25 * m * plr * CPI / EURUSD if plr else None  # 25 % of median, in nominal EUR/month
    rows.append(dict(iso3=c, country=name, region=reg, median_year=y,
        median_day_ppp=round(day, 2), median_month_ppp=round(m, 1),
        price_level=round(plr, 3) if plr else '',
        capita10_ppp=round(cap10, 1) if cap10 else '',
        capita10_pct_of_median=round(100 * cap10 / m, 1) if cap10 else '',
        safe25_eur_month=round(safe25_eur, 1) if safe25_eur else '',
        check='exchange rate?' if plr and (plr > 1.5 or plr < 0.15) else ''))
rows.sort(key=lambda r: r['median_day_ppp'])
w = csv.DictWriter(open(out, 'w', encoding='utf-8', newline=''), fieldnames=list(rows[0]))
w.writeheader(); w.writerows(rows)
print(len(rows), 'countries')
sel = ['BDI','COD','MWI','ETH','NGA','KEN','IND','BGD','PAK','IDN','PHL','EGY','BRA','MEX','CHN','IRN','TUR','ZAF','POL','ESP','FRA','GBR','DEU','FIN','USA','CHE','NOR','LUX']
for r in rows:
    if r['iso3'] in sel: print(r['iso3'], r['median_year'], r['median_day_ppp'], r['median_month_ppp'], r['price_level'], r['capita10_pct_of_median'], r['safe25_eur_month'])
vals = [r for r in rows if r['capita10_pct_of_median'] != '' and not r['check']]
print('flagged:', [r['iso3'] for r in rows if r['check']])
for t in (5, 10, 25, 50):
    print('countries where 10 Capita >', t, '% of median:', sum(1 for r in vals if r['capita10_pct_of_median'] > t))
