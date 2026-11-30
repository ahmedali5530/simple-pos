/** Phase 7 host-evaluated declarative price rules (mirrors platform-declarative). */

export interface PosPriceRule {
  package_id: string
  id: string
  label: string
  percent_off_total?: number | null
  always: boolean
  days_of_week: number[]
  min_subtotal?: number | null
}

/** Weekday as host uses it: Mon=0 … Sun=6. */
export function hostWeekday(date = new Date()): number {
  return (date.getDay() + 6) % 7
}

export function applyPriceRules(
  subtotal: number,
  rules: PosPriceRule[],
  weekday: number = hostWeekday(),
): { total: number; discount: number } {
  if (subtotal <= 0 || rules.length === 0) {
    return { total: subtotal, discount: 0 }
  }
  // JS getDay: 0=Sun…6=Sat → host uses Mon=0…Sun=6
  let total = subtotal
  let discount = 0
  for (const rule of rules) {
    const percent = rule.percent_off_total
    if (percent == null || percent < 1 || percent > 100) continue
    const dayOk =
      rule.always ||
      rule.days_of_week.length === 0 ||
      rule.days_of_week.includes(weekday)
    const minOk = rule.min_subtotal == null || total >= rule.min_subtotal
    const whenOk =
      rule.always || rule.days_of_week.length > 0 || rule.min_subtotal != null
    if (!(dayOk && minOk && whenOk)) continue
    if (!rule.always && rule.days_of_week.length === 0 && rule.min_subtotal == null) continue
    const slice = Math.floor((total * percent) / 100)
    if (slice <= 0) continue
    discount += slice
    total = Math.max(1, total - slice)
  }
  return { total, discount }
}
