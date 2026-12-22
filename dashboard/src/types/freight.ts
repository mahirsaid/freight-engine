export type CargoForm =
  | "RawBlockOrBoulder"
  | "PalletizedBulkStone"
  | "FullSlab"
  | "ArchitecturalCladdingOrCutToSize"
  | "CratedTileOrMosaic";

export type PackagingKind =
  | "SteelAFrame"
  | "HardwoodAFrame"
  | "PaddedVerticalCrate"
  | "Ispm15HorizontalCrate"
  | "BandedRigidPallet"
  | "TimberDunnage"
  | "Unpackaged";

export interface DimensionsInches {
  length_in: number;
  width_or_thickness_in: number;
  height_in: number;
}

export interface CartLine {
  line_id: number;
  form: CargoForm;
  packaging: PackagingKind;
  quantity: number;
  net_weight_lbs: number;
  tare_weight_lbs: number;
  max_piece: DimensionsInches;
}

export interface DestinationAddress {
  street: string;
  city: string;
  state: string;
  postal_code: string;
  country_code: string;
}



export interface QualifyHttpRequest {
  address: DestinationAddress;
  qualification: {
    required_trailer_ft: number;
    ltl_eligible: boolean;
    liftgate_requested: boolean;
    appointment_required: boolean;
    site_override: SiteOverrideInput;
    gate_override: GateOverride | null;
  };
}

export interface QuoteFlowRequest {
  origin_postal_code: string;
  origin_country_code: string;
  destination: DestinationAddress;
  cart: CartLine[];
  liftgate_requested: boolean;
  appointment_required: boolean;
  needs_unload_assist: boolean;
  site_override: SiteOverrideInput;
 gate_override: GateOverride | null;
}

export interface LockedQuote {
  quote_id: string;
  total_cents: number;
  total_gross_lbs: number;
  expires_at_unix_secs: number;
  carrier_code: string;
  accessorials: {
    residential_delivery: boolean;
    liftgate_requested: boolean;
    limited_access_jobsite: boolean;
    delivery_appointment_required: boolean;
  };
}

export interface ShipmentPlan {
  plan_index: number;
  derived_handling: string;
  total_net_lbs: number;
  total_tare_lbs: number;
  total_gross_lbs: number;
  ltl_eligible: boolean;
  overweight_permit_required: boolean;
  requirements: {
    air_ride: boolean;
    a_frame_required: boolean;
    no_cross_dock: boolean;
    tarp_or_enclosed: boolean;
    equipment: string;
  };
}

export interface QuotedShipmentOption {
  plan: ShipmentPlan;
  locked_quote: LockedQuote;
  unload_assist: unknown | null;
}

export type QuoteOutcome =
  | { Quoted: { verdict: Record<string, unknown>; shipments: QuotedShipmentOption[] } }
  | { SiteActionRequired: { verdict: Record<string, unknown>; plans: ShipmentPlan[] } }
  | { FallbackOptions: { verdict: Record<string, unknown>; plans: ShipmentPlan[]; shuttle_partners: unknown } };

export interface DriverFairnessNotes {
  turnaround_notes: string;
  ground_surface: string;
  unloading_equipment: string;
  gate_details: string;
  site_or_gate_contact: string;
  delivery_window: string;
}

export interface CheckoutRequest {
  quote_id: string;
  payment_token: string;
  driver_notes: DriverFairnessNotes;
  idempotency_key: string;
}

export type CheckoutOutcome =
  | {
      Captured: {
        order_id: string;
        payment_id: string;
        shipment_id: string;
        captured_cents: number;
        pro_number: string;
      };
    }
  | { DispatchedCapturePending: { shipment: Record<string, unknown>; capture_error: string } }
  | { VoidedAfterDispatchFailure: { voided: Record<string, unknown>; dispatch_error: string } };

export interface ServiceHealthItem {
  id: string;
  name: string;
  address: string;
  status: "Healthy" | "Offline";
  httpStatus: number | null;
}

export interface IntegrationStatusItem {
  category: string;
  provider: string;
  owner: "freight-engine" | "payment-service";
  mode: string;
  credentialsInUi: "Read-Only (Server Env)";
}

export interface SystemStatusResponse {
  checkedAt: string;
  services: ServiceHealthItem[];
  integrations: IntegrationStatusItem[];
}
export type TurnaroundKind =
  | "DriveThrough"
  | "PavedCulDeSacOrDock"
  | "Insufficient";

export type GroundSurface =
  | "Paved"
  | "CompactedGravel"
  | "SoftDirtOrMud";

export interface ConstructionOverride {
  turnaround: TurnaroundKind;
  ground_surface: GroundSurface;
  superintendent_phone: string;
  gate_window: string;
}

export interface GateOverride {
  service_gate_clearance_inches: number;
  hoa_allows_53ft_semi: boolean;
  gate_code_or_guard_phone: string;
  vendor_hours: string;
}

export type SiteOverrideInput =
  | "NoneProvided"
  | "ConfirmedFinishedResidential"
  | { ActiveConstruction: ConstructionOverride };

export type SiteVerdict =
  | { Approved: { address_class: string; max_trailer_ft: number; accessorials: Record<string, boolean> } }
  | { NeedsConstructionOverride: { missing_fields: string[] } }
  | { NeedsGateOverride: { missing_fields: string[] } }
  | { FallbackOnly: { reason: string; allowed_fallbacks: string[] } }
  | { ManualVerificationRequired: { reason: string } };