import { reactive } from 'vue'
import { api, ApiError, request, type Me } from './api'
import type { BillingOverview, Cycle, Invoice, InvoiceWithLinks } from './billing'

// Typed client of the owner back-office API (/api/v1/web/shops/{shop}/...). Every write there is one sync event
// the kassas already apply, so the answer always says "saved, the kassas get it when they are online".

export interface Product {
  id: string; name: string; barcode: string; pack_barcode: string | null; category: string; sku: string
  unit: string; is_weighed: boolean; pack_qty: number; stock_qty: number; min_stock_qty: number; min_qty: number; max_qty: number
  cost_price: number; sale_price: number; pack_sale_price: number | null; is_marked: boolean; is_active: boolean
  expiry_date: string | null; expiry_days: number | null; created_at: string; updated_at: string
  mxik?: string; package_code?: string; vat_percent?: number
}
export interface Day { date: string; revenue: number; receipts: number; profit: number }
export interface TopProduct { product_id: string; name: string; qty: number; revenue: number; profit: number; is_weighed: boolean }
export interface Dashboard {
  from: string; to: string; revenue: number; refunds: number; net_revenue: number; receipts: number; refund_count: number
  avg_check: number; gross_profit: number; discounts: number; cash: number; card: number; nasiya: number
  days: Day[]; top_products: TopProduct[]; low_stock_count: number; customer_debt_uzs: number; supplier_debt_uzs: number
}
export interface SaleItem {
  id: string; product_id: string; product_name: string; barcode: string; sold_as_pack: boolean; pack_qty: number
  input_qty: number; base_qty: number; unit_price: number; unit_cost: number; line_total: number; line_profit: number; marking_code: string | null
}
export interface Sale {
  id: string; receipt_number: number; kassa_no: number; shift_id: string; cashier_name: string; payment_method: string
  customer_name: string; subtotal_uzs: number; discount_uzs: number; total_uzs: number; paid_uzs: number; change_uzs: number
  cash_uzs: number; card_uzs: number; debt_uzs: number; total_cost_uzs: number; net_profit_uzs: number; is_refund: boolean
  refund_of_sale_id: string; created_at: string; items_count: number; items?: SaleItem[]; refunds?: Sale[]
}
export interface Movement { id: string; kind: string; product_id: string; product_name: string; qty_delta: number; total_uzs: number; note: string; actor: string; created_at: string; is_weighed: boolean }
export interface Intake {
  id: string; supplier_id: string | null; supplier_name: string; product_id: string; product_name: string; packs_qty: number; units_qty: number
  pack_qty: number; total_base_qty: number; unit_cost: number; pack_cost: number; total_cost: number; paid_uzs: number; debt_uzs: number
  notes: string; created_by: string; created_at: string; expiry_date?: string; is_weighed: boolean
}
export interface Writeoff { id: string; product_id: string; product_name: string; qty_base: number; unit_cost: number; total_loss: number; reason: string; created_by: string; created_at: string; is_weighed: boolean }
export interface Party {
  id: string; name: string; phone: string; balance_uzs: number; created_at: string; updated_at: string; last_tx_at: string
  notes: string; deadline_at: string; profile_updated_at: string
}
export interface PartyInput { name?: string; phone?: string; notes?: string; deadline_at?: string; expected_updated_at?: string }
/** Shop-wide receipt / shop settings that sync to every kassa (printer, paper, copies stay on each kassa). */
export interface ShopSettingValues { store_name: string; store_phone: string; receipt_address: string; receipt_tagline: string; receipt_footer: string }
export interface ShopSettings { settings: ShopSettingValues; stamps: Record<string, string>; updated_at: string; updated_by: string }
export interface QuickItem { product_id: string; name: string; barcode: string; sale_price: number; active: boolean; missing: boolean }
export interface QuickGroup { id: string; name: string; position: number; items: QuickItem[] }
export interface QuickProducts { groups: QuickGroup[]; updated_at: string; updated_by: string }
export interface QuickGroupInput { id?: string; name: string; items: string[] }
export interface LedgerLine { id: string; tx_type: string; amount_uzs: number; delta_uzs: number; payment_method: string; note: string; created_by: string; created_at: string; kassa_no: number }
export interface CashOp { id: string; kind: string; amount_uzs: number; reason: string; note: string; created_by: string; created_at: string }
export interface CartRemoval { id: string; cashier_name: string; product_name: string; qty_base: number; unit: string; amount: number; action: string; created_at: string }
export interface Shift {
  id: string; shift_number: number; cashier_name: string; opened_at: string; closed_at: string | null; opening_cash: number
  expected_cash: number; actual_cash: number | null; cash_diff: number | null; total_cash_sales: number; total_card_sales: number
  total_debt_sales: number; total_refunds: number; total_sales_count: number; net_profit: number; status: string; kassa_no: number
  cash_diff_reason: string; closed_by: string; close_kind: string; counted: boolean; handover_status: string
  handover_cash: number | null; handover_at: string | null; handover_by: string; is_forgotten: boolean; attention: string[]
  cash_ops?: CashOp[]; cart_removals?: CartRemoval[]
}
export interface Staff { id: string; full_name: string; role: string; active: boolean; phone: string; max_discount_pct: number; updated_at: string; has_pin: boolean }
export interface Heartbeat {
  last_seen?: string; version?: string; pending?: number; failed?: number; last_backup_at?: string
  printer_status?: string; last_error?: string; outbox_pending?: number; license_state?: string; free_disk_bytes?: number; clock_skew_sec?: number
}
export interface Device { device_id: string; kassa_no: number; app_version: string; first_seen: string; last_seen: string; heartbeat?: Heartbeat }
export interface ModuleDef { code: string; kind: 'general' | 'cafe' | 'soon' }
export interface Modules { business_type: string; chosen_type?: string; configured: boolean; modules: Record<string, boolean>; effective: string[]; registry: ModuleDef[]; defaults: Record<string, string[]> }

export interface ProductInput {
  name: string; barcode: string; pack_barcode: string; category: string; sku?: string; unit: string; pack_qty: number
  sale_price: number; pack_sale_price: number; cost_price: number; min_stock_qty: number; min_qty: number; max_qty: number
  is_marked: boolean; is_active?: boolean; expected_updated_at?: string
  mxik?: string; package_code?: string; vat_percent?: number
}
export interface IntakeInput {
  product_id: string; packs: number; units: number; unit_cost?: number; pack_cost?: number; paid_uzs?: number
  supplier_id?: string; supplier_name?: string; expiry_date?: string; notes?: string
}
export interface StaffInput { full_name: string; role: string; pin?: string; phone?: string; max_discount_pct?: number; active?: boolean }

export type Query = Record<string, string | number | undefined | null>

export function qs(q: Query = {}): string {
  const p = new URLSearchParams()
  for (const [k, v] of Object.entries(q)) if (v !== undefined && v !== null && v !== '') p.set(k, String(v))
  const s = p.toString()
  return s ? '?' + s : ''
}

const shopPath = (shop: string) => `/shops/${encodeURIComponent(shop)}`
const id = (v: string) => encodeURIComponent(v)

/** Same-origin download URL of a CSV export (the cookie authenticates the GET). */
export function exportUrl(shop: string, kind: 'sales' | 'products' | 'stock', q: Query = {}): string {
  return `/api/v1/web${shopPath(shop)}/export/${kind}.csv${qs(q)}`
}

export function bo(shop: string) {
  const b = shopPath(shop)
  return {
    dashboard: (q: Query) => request<Dashboard>('GET', `${b}/dashboard${qs(q)}`),
    sales: (q: Query) => request<{ sales: Sale[]; next_offset: number | null }>('GET', `${b}/sales${qs(q)}`),
    sale: (sid: string) => request<Sale>('GET', `${b}/sales/${id(sid)}`),
    products: (q: Query) => request<{ products: Product[]; next_offset: number | null }>('GET', `${b}/products${qs(q)}`),
    product: (pid: string) => request<Product>('GET', `${b}/products/${id(pid)}`),
    createProduct: (p: ProductInput) => request<{ product: Product; event_id: string }>('POST', `${b}/products`, p),
    updateProduct: (pid: string, p: ProductInput) => request<{ product: Product; event_id: string }>('PUT', `${b}/products/${id(pid)}`, p),
    setPrice: (pid: string, p: { sale_price?: number; pack_sale_price?: number; cost_price?: number; expected_updated_at?: string }) =>
      request<{ product: Product }>('PATCH', `${b}/products/${id(pid)}/price`, p),
    setLevels: (pid: string, p: { min_stock_qty?: number; min_qty?: number; max_qty?: number; expected_updated_at?: string }) =>
      request<{ product: Product }>('PATCH', `${b}/products/${id(pid)}/levels`, p),
    adjustStock: (pid: string, delta: number, reason: string) => request<{ product: Product }>('POST', `${b}/products/${id(pid)}/stock-adjust`, { delta, reason }),
    movements: (limit = 100) => request<Movement[]>('GET', `${b}/movements${qs({ limit })}`),
    intakes: (q: Query) => request<{ intakes: Intake[] }>('GET', `${b}/intakes${qs(q)}`),
    createIntake: (p: IntakeInput) => request<{ ok: boolean; total_base_qty: number; total_cost: number; debt_uzs: number; product: Product }>('POST', `${b}/intakes`, p),
    writeoffs: (q: Query) => request<{ writeoffs: Writeoff[] }>('GET', `${b}/writeoffs${qs(q)}`),
    createWriteoff: (p: { product_id: string; qty_base: number; reason: string }) => request<{ ok: boolean }>('POST', `${b}/writeoffs`, p),
    suppliers: () => request<{ suppliers: Party[] }>('GET', `${b}/suppliers`),
    customers: () => request<{ customers: Party[] }>('GET', `${b}/customers`),
    party: (kind: 'suppliers' | 'customers', pid: string) => request<{ party: Party; ledger: LedgerLine[] }>('GET', `${b}/${kind}/${id(pid)}`),
    pay: (kind: 'suppliers' | 'customers', pid: string, p: { amount_uzs: number; payment_method?: string; note?: string }) =>
      request<{ party: Party; ledger: LedgerLine[] }>('POST', `${b}/${kind}/${id(pid)}/payments`, p),
    createParty: (kind: 'suppliers' | 'customers', p: PartyInput) =>
      request<{ party: Party; ledger: LedgerLine[]; event_id: string }>('POST', `${b}/${kind}`, p),
    updateParty: (kind: 'suppliers' | 'customers', pid: string, p: PartyInput) =>
      request<{ party: Party; ledger: LedgerLine[]; event_id: string }>('PUT', `${b}/${kind}/${id(pid)}`, p),
    settings: () => request<ShopSettings>('GET', `${b}/settings`),
    putSettings: (settings: Partial<ShopSettingValues>) => request<ShopSettings & { event_id: string }>('PUT', `${b}/settings`, { settings }),
    quickProducts: () => request<QuickProducts>('GET', `${b}/quick-products`),
    putQuickProducts: (groups: QuickGroupInput[], expected_updated_at?: string) =>
      request<QuickProducts & { event_id: string }>('PUT', `${b}/quick-products`, { groups, expected_updated_at }),
    shifts: (q: Query) => request<{ shifts: Shift[]; next_cursor: string | null }>('GET', `${b}/shifts${qs(q)}`),
    shift: (sid: string) => request<Shift>('GET', `${b}/shifts/${id(sid)}`),
    acceptShift: (sid: string, received_cash: number) => request<Shift>('POST', `${b}/shifts/${id(sid)}/accept`, { received_cash, accepted_by: 'Egasi (veb)' }),
    staff: () => request<{ staff: Staff[] }>('GET', `${b}/staff`),
    createStaff: (p: StaffInput) => request<{ staff: Staff }>('POST', `${b}/staff`, p),
    updateStaff: (sid: string, p: StaffInput) => request<{ staff: Staff }>('PUT', `${b}/staff/${id(sid)}`, p),
    devices: () => request<{ devices: Device[] }>('GET', `${b}/devices`),
    modules: () => request<Modules>('GET', `${b}/modules`),
    putModules: (p: { business_type: string; modules: Record<string, boolean> }) => request<Modules>('PUT', `${b}/modules`, p),
    billing: () => request<BillingOverview>('GET', `${b}/billing`),
    invoices: () => request<{ invoices: Invoice[] }>('GET', `${b}/billing/invoices`),
    createInvoice: (plan_code: string, billing_cycle: Cycle) => request<InvoiceWithLinks>('POST', `${b}/billing/invoices`, { plan_code, billing_cycle }),
    payLinks: (iid: string) => request<InvoiceWithLinks>('GET', `${b}/billing/invoices/${id(iid)}/pay-links`),
  }
}

/** Uzbek message for a failed back-office call. */
export function boError(e: unknown): string {
  if (!(e instanceof ApiError)) return 'Xatolik yuz berdi. Qayta urinib ko‘ring.'
  if (e.network) return 'Internetga ulanib bo‘lmadi. Ulanishni tekshirib, qayta urining.'
  const m: Record<string, string> = {
    not_found: 'Topilmadi.',
    stale: 'Bu ma’lumotni hozirgina boshqa joyda (kassada) o‘zgartirishdi. Sahifani yangilab, qayta saqlang.',
    phone_taken: 'Bu telefon raqam boshqa hamkorda bor.',
    name_taken: 'Bunday nomli hamkor allaqachon bor.',
    invalid_note: 'Izoh juda uzun (300 belgigacha).',
    invalid_deadline: 'To‘lov muddati noto‘g‘ri (sana tanlang).',
    unknown_setting: 'Bu sozlamani vebdan o‘zgartirib bo‘lmaydi.',
    invalid_store_name: 'Do‘kon nomini kiriting (kamida 2 belgi).',
    invalid_receipt_address: 'Manzil 60 belgidan oshmasin.',
    invalid_receipt_tagline: 'Chek sarlavhasi 40 belgidan oshmasin.',
    invalid_receipt_footer: 'Chek oxiridagi matn 60 belgidan oshmasin.',
    invalid_mxik: 'MXIK kodi aynan 17 ta raqam bo‘lishi kerak.',
    invalid_package_code: 'O‘ram kodi faqat raqam (10 tagacha).',
    invalid_vat: 'QQS 0 dan 100 gacha bo‘lsin.',
    invalid_groups: 'Bo‘limlar noto‘g‘ri: nomi 2–40 belgi, takrorlanmasin; 12 tagacha bo‘lim, har birida 60 tagacha tovar.',
    barcode_taken: 'Bu shtrix-kod boshqa tovarda bor (arxivdagi tovarda ham bo‘lishi mumkin).',
    pack_barcode_taken: 'Bu blok shtrix-kodi boshqa tovarda bor.',
    unit_locked: 'Qoldig‘i yoki tarixi bor tovarning o‘lchov birligini o‘zgartirib bo‘lmaydi.',
    pin_taken: 'Bu PIN boshqa xodimda band. Boshqa PIN tanlang.',
    pin_required: 'PIN-kod kiriting (4 ta raqam).',
    invalid_pin: 'PIN-kod aynan 4 ta raqam bo‘lishi kerak.',
    invalid_name: 'Nomini to‘g‘ri kiriting.',
    invalid_phone: 'Telefon raqam noto‘g‘ri. Format: +998 90 123 45 67.',
    invalid_role: 'Rolni tanlang.',
    invalid_barcode: 'Shtrix-kod noto‘g‘ri (bo‘sh joysiz, 64 belgigacha).',
    invalid_pack_barcode: 'Blok shtrix-kodi noto‘g‘ri yoki asosiy shtrix-kod bilan bir xil.',
    invalid_price: 'Narx noto‘g‘ri.',
    invalid_levels: 'Min/max qiymatlari noto‘g‘ri (max min dan kichik bo‘lmasin).',
    invalid_pack_qty: 'Blokdagi dona soni 1 dan 10 000 gacha bo‘lsin.',
    invalid_quantity: 'Miqdor noto‘g‘ri.',
    invalid_reason: 'Sababini yozing.',
    invalid_amount: 'Summa noto‘g‘ri.',
    amount_exceeds_debt: 'To‘lov qarzdan katta bo‘lishi mumkin emas.',
    no_debt: 'Bu mijozning qarzi yo‘q.',
    supplier_required: 'To‘lanmagan qismi bor: ta’minotchini tanlang yoki nomini yozing.',
    product_archived: 'Tovar arxivda.',
    owner_protected: 'Do‘kon egasini vebdan o‘zgartirib bo‘lmaydi: PIN har kassada o‘zgartiriladi.',
    shift_not_pending: 'Bu smena allaqachon qabul qilingan yoki hali yopilmagan.',
    invalid_period: 'Davr noto‘g‘ri (eng ko‘pi 366 kun).',
    busy: 'Server band. Birozdan keyin qayta urining.',
    module_not_available: 'Bu modul hali tayyor emas.',
    invalid_plan: 'Bu tarifni tanlab bo‘lmaydi (bepul tarif uchun to‘lov kerak emas).',
    invalid_cycle: 'To‘lov davrini tanlang: oylik yoki yillik.',
    invoice_in_progress: 'Oldingi hisob-faktura bo‘yicha to‘lov hozir amalga oshirilmoqda. Bir necha daqiqadan keyin qayta urining.',
    invoice_not_payable: 'Bu hisob-faktura allaqachon to‘langan yoki bekor qilingan. Sahifani yangilang.',
    billing_requires_postgresql: 'Onlayn obuna hali yoqilmagan. Tez orada shu yerda bo‘ladi.',
  }
  return m[e.code] ?? 'Xatolik yuz berdi. Qayta urinib ko‘ring.'
}

export function shiftBadge(s: Pick<Shift, 'status' | 'is_forgotten' | 'handover_status'>): { text: string; cls: string } {
  if (s.status === 'open') return s.is_forgotten ? { text: 'Yopilmay qolgan', cls: 'bg-danger-soft text-danger' } : { text: 'Ochiq', cls: 'bg-brand-soft text-brand-ink' }
  if (s.handover_status === 'pending') return { text: 'Naqd qabul qilinmagan', cls: 'bg-warn-soft text-warn' }
  if (s.handover_status === 'accepted') return { text: 'Qabul qilingan', cls: 'bg-line/70 text-ink' }
  return { text: 'Yopilgan', cls: 'bg-line/70 text-ink' }
}

export const SAVED_NOTE ='Saqlandi. Kassalar internetga ulanganda o‘zlari oladi.'

// --- shell state: the logged-in account and the selected shop (shared by every /kabinet page) -----------------

const SHOP_KEY = 'bz_shop'

export const shell = reactive({
  status: 'loading' as 'loading' | 'ready' | 'error' | 'out',
  me: null as Me | null,
  shopId: '',
})

/** Message for a failed call; a 401 also ends the shell session (the shell then goes to the login page). */
export function failMessage(e: unknown): string {
  if (e instanceof ApiError && e.status === 401) shell.status = 'out'
  return boError(e)
}

export function currentShop() {
  return shell.me?.shops.find((s) => s.shop_id === shell.shopId) ?? null
}

export function selectShop(shopId: string) {
  shell.shopId = shopId
  try { localStorage.setItem(SHOP_KEY, shopId) } catch { /* private mode */ }
}

/** Loads /me and picks the shop (remembered one, else the first). Sets status 'out' on 401. */
export async function loadShell(): Promise<void> {
  try {
    const me = await api.me()
    shell.me = me
    let saved = ''
    try { saved = localStorage.getItem(SHOP_KEY) ?? '' } catch { /* ignore */ }
    const ids = me.shops.map((s) => s.shop_id)
    shell.shopId = ids.includes(shell.shopId) ? shell.shopId : ids.includes(saved) ? saved : ids[0] ?? ''
    shell.status = 'ready'
  } catch (e) {
    shell.status = e instanceof ApiError && e.status === 401 ? 'out' : 'error'
  }
}
