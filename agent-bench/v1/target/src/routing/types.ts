export interface RouteStop {
  id: string;
  address: { line1: string; city: string; postalCode: string; country: string };
  zone: string;
  estimatedArrival: string;
}

export interface DeliveryRoute {
  id: string;
  name: string;
  zone: string;
  stops: RouteStop[];
  promisedDate: string;
  cutoff: string;
  carrier: string;
  status: "planned" | "in_progress" | "completed";
}