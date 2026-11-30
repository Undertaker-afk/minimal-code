/** Demo customers and promotions. Passwords are for local demos only. */
export interface DemoCustomer {
  email: string;
  password: string;
  name: string;
  phone?: string;
  address: { label: string; line1: string; city: string; postalCode: string; country: string };
}

export const DEMO_CUSTOMERS: DemoCustomer[] = [
  { email: "lena.hoffmann@example.com", password: "demo-password", name: "Lena Hoffmann", phone: "+49 30 1234567", address: { label: "Home", line1: "Kastanienallee 12", city: "Berlin", postalCode: "10435", country: "DE" } },
  { email: "jonas.weber@example.com", password: "demo-password", name: "Jonas Weber", address: { label: "Home", line1: "Sendlinger Str. 4", city: "München", postalCode: "80331", country: "DE" } },
  { email: "sophie.martin@example.com", password: "demo-password", name: "Sophie Martin", address: { label: "Home", line1: "12 Rue des Martyrs", city: "Paris", postalCode: "75009", country: "FR" } },
  { email: "daan.devries@example.com", password: "demo-password", name: "Daan de Vries", phone: "+31 20 555 0101", address: { label: "Work", line1: "Herengracht 210", city: "Amsterdam", postalCode: "1016 BS", country: "NL" } },
  { email: "giulia.rossi@example.com", password: "demo-password", name: "Giulia Rossi", address: { label: "Home", line1: "Via Torino 40", city: "Milano", postalCode: "20123", country: "IT" } },
  { email: "anna.gruber@example.com", password: "demo-password", name: "Anna Gruber", address: { label: "Home", line1: "Neubaugasse 7", city: "Wien", postalCode: "1070", country: "AT" } },
];

export interface DemoPromotion {
  definition: Record<string, unknown>;
  codes: string[];
}

export const DEMO_PROMOTIONS: DemoPromotion[] = [
  {
    definition: { id: "free-shipping-50", title: "Free shipping over €50", description: "Orders of €50 or more ship free.", condition: { type: "min_subtotal", amount: 5000 }, action: { type: "free_shipping" }, stackable: true },
    codes: [],
  },
  {
    definition: { id: "welcome-10", title: "10 % off your first order", description: "New customers save 10 % on everything.", action: { type: "percent_off", percent: 10 }, requiresCoupon: true, limits: { perCustomer: 1 } },
    codes: ["WELCOME10"],
  },
  {
    definition: { id: "tea-week", title: "15 % off all tea", description: "Stock up on loose-leaf tea.", action: { type: "percent_off", percent: 15, category: "tea" }, requiresCoupon: true },
    codes: ["TEA15"],
  },
  {
    definition: { id: "five-off-40", title: "€5 off orders over €40", description: "Spend €40 and save €5.", condition: { type: "min_subtotal", amount: 4000 }, action: { type: "amount_off", amount: 500 }, requiresCoupon: true, limits: { total: 500 } },
    codes: ["SAVE5"],
  },
  {
    definition: { id: "ship-free-code", title: "Free shipping code", description: "Free standard shipping on any order.", action: { type: "free_shipping" }, requiresCoupon: true, stackable: true },
    codes: ["FREESHIP"],
  },
];
