import type { Cents } from "../money";

/** A demo product: the core `Product` fields plus copy and opening stock. */
export interface DemoProduct {
  sku: string;
  name: string;
  category: string;
  price: Cents;
  tags: string[];
  stock: number;
  description: string;
}

/** Copy for the eight products of the core seed (`src/seed.ts`), keyed by SKU. */
export const CORE_DESCRIPTIONS: Record<string, { stock: number; description: string }> = {
  "TEA-001": { stock: 40, description: "Steamed sencha from Kagoshima with a grassy, sweet finish. Brew at 70 °C for two minutes." },
  "TEA-002": { stock: 55, description: "A brisk Assam breakfast blend that takes milk well. Malty, full-bodied and forgiving." },
  "TEA-003": { stock: 30, description: "Black tea with cardamom, cinnamon, ginger and clove. Simmer with milk for a proper chai." },
  "MUG-001": { stock: 24, description: "Hand-thrown 350 ml mug with a satin glaze and a thumb-friendly handle. Dishwasher safe." },
  "MUG-002": { stock: 18, description: "Double-walled steel mug that keeps coffee hot for four hours and fits most cup holders." },
  "KET-001": { stock: 9, description: "1 l pour-over kettle with a precise gooseneck spout and a built-in thermometer." },
  "CHO-001": { stock: 60, description: "72 % single-origin dark chocolate from Peru with notes of red fruit." },
  "CHO-002": { stock: 3, description: "Creamy 38 % milk chocolate made with Alpine milk. Our most-gifted bar." },
};

/** Additional products for the demo shop. Prices in cents. */
export const DEMO_PRODUCTS: DemoProduct[] = [
  { sku: "TEA-004", name: "Jasmine Pearls", category: "tea", price: 890, tags: ["green", "floral"], stock: 22, description: "Hand-rolled green tea scented with fresh jasmine blossoms over several nights." },
  { sku: "TEA-005", name: "Earl Grey Supreme", category: "tea", price: 620, tags: ["black", "bergamot"], stock: 35, description: "Ceylon black tea with cold-pressed bergamot oil and a few cornflower petals." },
  { sku: "TEA-006", name: "Rooibos Vanilla", category: "tea", price: 480, tags: ["herbal", "caffeine-free"], stock: 28, description: "South African rooibos with Madagascan vanilla. Naturally caffeine free." },
  { sku: "TEA-007", name: "Genmaicha", category: "tea", price: 540, tags: ["green", "toasted"], stock: 19, description: "Bancha green tea blended with toasted brown rice for a nutty, savoury cup." },
  { sku: "TEA-008", name: "Ceremonial Matcha", category: "tea", price: 2400, tags: ["green", "organic", "matcha"], stock: 12, description: "Stone-ground first-harvest tencha from Uji. Whisk with 80 °C water." },
  { sku: "TEA-009", name: "Peppermint Leaves", category: "tea", price: 390, tags: ["herbal", "caffeine-free", "organic"], stock: 44, description: "Whole peppermint leaves from Bavaria. Cooling, bright and great iced." },
  { sku: "TEA-010", name: "Oolong Milk", category: "tea", price: 1150, tags: ["oolong"], stock: 8, description: "Taiwanese Jin Xuan oolong with a naturally creamy texture. Rebrew four times." },
  { sku: "COF-001", name: "Ethiopia Yirgacheffe", category: "coffee", price: 1490, tags: ["light-roast", "single-origin"], stock: 26, description: "Washed heirloom beans with bergamot, lemon and jasmine notes. 250 g whole bean." },
  { sku: "COF-002", name: "Colombia Huila", category: "coffee", price: 1290, tags: ["medium-roast", "single-origin"], stock: 31, description: "Caramel sweetness and a round body. An easy everyday filter coffee. 250 g." },
  { sku: "COF-003", name: "House Espresso", category: "coffee", price: 1190, tags: ["espresso", "blend"], stock: 40, description: "Brazil and Guatemala blend roasted for espresso: cocoa, hazelnut, low acidity." },
  { sku: "COF-004", name: "Decaf Mexico", category: "coffee", price: 1350, tags: ["decaf", "medium-roast"], stock: 14, description: "Mountain-water decaffeinated beans that still taste like coffee. 250 g." },
  { sku: "COF-005", name: "Cold Brew Packs", category: "coffee", price: 990, tags: ["cold-brew"], stock: 20, description: "Six coarse-ground filter packs. Steep overnight in a litre of cold water." },
  { sku: "COF-006", name: "Kenya Nyeri AA", category: "coffee", price: 1690, tags: ["light-roast", "single-origin"], stock: 6, description: "Blackcurrant, grapefruit and a syrupy body from the slopes of Mount Kenya." },
  { sku: "KIT-001", name: "Pour-Over Dripper", category: "kitchen", price: 2400, tags: ["brewing", "ceramic"], stock: 15, description: "Porcelain cone dripper with spiral ribs for an even extraction. Size 02." },
  { sku: "KIT-002", name: "French Press 1 l", category: "kitchen", price: 3900, tags: ["brewing", "glass"], stock: 11, description: "Borosilicate glass press with a four-layer steel filter. Makes eight cups." },
  { sku: "KIT-003", name: "Burr Grinder", category: "kitchen", price: 8900, tags: ["brewing", "steel"], stock: 5, description: "Hand grinder with conical steel burrs and 40 click settings from espresso to press." },
  { sku: "KIT-004", name: "Digital Scale", category: "kitchen", price: 2900, tags: ["brewing"], stock: 17, description: "0.1 g resolution scale with a built-in timer. Brews by ratio, not by guesswork." },
  { sku: "KIT-005", name: "Tea Infuser", category: "kitchen", price: 890, tags: ["steel", "tea-tools"], stock: 50, description: "Fine-mesh steel basket that fits mugs and teapots alike. Leaves room to unfurl." },
  { sku: "KIT-006", name: "Glass Teapot", category: "kitchen", price: 3400, tags: ["glass", "tea-tools"], stock: 9, description: "800 ml heat-resistant teapot with a removable infuser. Watch the leaves dance." },
  { sku: "KIT-007", name: "Milk Frother", category: "kitchen", price: 1990, tags: ["steel"], stock: 13, description: "Battery-powered whisk for lattes and matcha. Rinse under the tap to clean." },
  { sku: "KIT-008", name: "Bamboo Whisk", category: "kitchen", price: 1450, tags: ["matcha", "tea-tools"], stock: 16, description: "100-prong chasen carved from a single piece of bamboo, made in Nara." },
  { sku: "CER-001", name: "Matcha Bowl", category: "ceramics", price: 3200, tags: ["ceramic", "matcha", "handmade"], stock: 7, description: "Wide chawan with a speckled ash glaze. Every bowl is slightly different." },
  { sku: "CER-002", name: "Espresso Cups Set", category: "ceramics", price: 2800, tags: ["ceramic", "espresso"], stock: 12, description: "Four 80 ml cups with thick walls that hold the heat. Matte charcoal." },
  { sku: "CER-003", name: "Kyusu Teapot", category: "ceramics", price: 5600, tags: ["ceramic", "handmade", "tea-tools"], stock: 4, description: "Side-handle clay teapot from Tokoname with a built-in fine strainer." },
  { sku: "CER-004", name: "Stoneware Plate", category: "ceramics", price: 1800, tags: ["ceramic", "handmade"], stock: 20, description: "22 cm plate with a raw rim and reactive glaze. Oven and dishwasher safe." },
  { sku: "CER-005", name: "Pour-Over Carafe", category: "ceramics", price: 3600, tags: ["ceramic", "brewing"], stock: 8, description: "600 ml carafe that pairs with our dripper. Holds the cone without wobbling." },
  { sku: "CER-006", name: "Tasting Cups", category: "ceramics", price: 2200, tags: ["ceramic", "tea-tools"], stock: 10, description: "Set of six small porcelain cups for gongfu sessions and side-by-side tastings." },
  { sku: "SNK-001", name: "Almond Biscotti", category: "snacks", price: 450, tags: ["baked", "vegetarian"], stock: 38, description: "Twice-baked Tuscan biscuits with whole almonds. Made for dunking." },
  { sku: "SNK-002", name: "Matcha Shortbread", category: "snacks", price: 590, tags: ["baked", "matcha"], stock: 24, description: "Buttery shortbread with a gentle matcha bitterness. Twelve pieces." },
  { sku: "SNK-003", name: "Salted Caramels", category: "snacks", price: 680, tags: ["sweet", "gluten-free"], stock: 30, description: "Soft caramels cooked in copper pans and finished with Breton sea salt." },
  { sku: "SNK-004", name: "Roasted Hazelnuts", category: "snacks", price: 520, tags: ["nuts", "vegan"], stock: 27, description: "Piedmont hazelnuts, slow roasted and lightly salted. 150 g." },
  { sku: "SNK-005", name: "Chocolate Coffee Beans", category: "snacks", price: 490, tags: ["sweet", "vegan"], stock: 2, description: "Espresso beans coated in dark chocolate. A small crunchy pick-me-up." },
  { sku: "PAN-001", name: "Wildflower Honey", category: "pantry", price: 950, tags: ["sweet", "local"], stock: 18, description: "Raw honey from Brandenburg meadows. Stir into tea once it has cooled a little." },
  { sku: "PAN-002", name: "Oat Barista Milk", category: "pantry", price: 290, tags: ["vegan", "dairy-free"], stock: 64, description: "Oat drink that foams like dairy and does not split in hot coffee. 1 l." },
  { sku: "PAN-003", name: "Cane Sugar Cubes", category: "pantry", price: 340, tags: ["sweet"], stock: 33, description: "Irregular brown sugar cubes with a light molasses flavour. 500 g." },
  { sku: "PAN-004", name: "Vanilla Syrup", category: "pantry", price: 790, tags: ["sweet", "vegan"], stock: 21, description: "Syrup made with real vanilla pods for lattes and cold brew. 250 ml." },
  { sku: "PAN-005", name: "Chai Concentrate", category: "pantry", price: 890, tags: ["spiced", "vegan"], stock: 0, description: "Brewed black tea and whole spices, sweetened with agave. Mix one to one with milk." },
  { sku: "TXT-001", name: "Linen Tea Towel", category: "textiles", price: 1600, tags: ["linen", "kitchen"], stock: 25, description: "Stonewashed Lithuanian linen that dries glasses without lint." },
  { sku: "TXT-002", name: "Canvas Apron", category: "textiles", price: 3800, tags: ["cotton", "barista"], stock: 9, description: "Heavy cotton apron with leather straps and a pocket for a thermometer." },
  { sku: "TXT-003", name: "Coffee Filter Cloth", category: "textiles", price: 1200, tags: ["cotton", "brewing", "reusable"], stock: 14, description: "Reusable flannel filters for pour-over. Rinse, dry, and use for months." },
  { sku: "TXT-004", name: "Wool Coasters", category: "textiles", price: 1400, tags: ["wool", "handmade"], stock: 19, description: "Set of four felted wool coasters in muted greys. Absorbent and quiet." },
  { sku: "TXT-005", name: "Tea Cosy", category: "textiles", price: 2600, tags: ["wool", "tea-tools"], stock: 6, description: "Quilted wool cosy that keeps a six-cup pot warm for an extra half hour." },
];
