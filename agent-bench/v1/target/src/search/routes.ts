import { json } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import { parseSearchQuery } from "./query";
import { relatedProducts } from "./related";
import type { DescriptionPort, SearchService } from "./search-service";
import { suggest } from "./suggest";

export function registerSearchRoutes(router: Router, service: SearchService, description: DescriptionPort): void {
  router.get("/api/search/suggest", (ctx) =>
    json({ suggestions: suggest(ctx.deps.catalog.all(), ctx.query.get("q") ?? "") }),
  );

  router.get("/api/search", (ctx) => json(service.search(parseSearchQuery(ctx.query))));

  router.get("/api/products/:sku/info", (ctx) => {
    const { catalog, inventory } = ctx.deps;
    const product = catalog.get(ctx.params.sku);
    if (!product) throw DomainError.notFound("product", ctx.params.sku);
    const stock = inventory.available(product.sku);
    return json({
      sku: product.sku,
      description: description(product.sku) ?? "",
      stock,
      inStock: stock > 0,
      related: relatedProducts(product, catalog.all()),
    });
  });
}
