"""Versioned boundary contracts. Missing operational facts are never inferred."""
from datetime import UTC, datetime
from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field, AwareDatetime, field_validator, model_validator

Natural = Annotated[int, Field(strict=True, ge=0)]
Positive = Annotated[int, Field(strict=True, gt=0)]
Identifier = Annotated[str, Field(min_length=1, max_length=200, pattern=r"^[A-Za-z0-9_.:@/-]+$")]


class Contract(BaseModel):
    model_config = ConfigDict(extra="forbid", validate_assignment=True)

    @field_validator("*", mode="after")
    @classmethod
    def utc_dates(cls, value):
        return value.astimezone(UTC) if isinstance(value, datetime) else value


class Evidence(Contract):
    reference: str = Field(min_length=1, max_length=1000)
    confidence: float = Field(ge=0, le=1)
    status: Literal["extracted", "operator_verified", "source_verified", "unknown"]


class Stop(Contract):
    address: str | None = None
    latitude: float | None = Field(default=None, ge=-90, le=90)
    longitude: float | None = Field(default=None, ge=-180, le=180)
    window_start: AwareDatetime | None = None
    window_end: AwareDatetime | None = None
    original_zone: str | None = None
    service_seconds: Natural | None = None

    @model_validator(mode="after")
    def valid_window(self):
        if self.window_start and self.window_end and self.window_end < self.window_start:
            raise ValueError("window end precedes start")
        if (self.latitude is None) != (self.longitude is None):
            raise ValueError("coordinates must be a pair")
        return self


class Piece(Contract):
    id: Identifier
    length_mm: Positive | None = None
    width_mm: Positive | None = None
    height_mm: Positive | None = None
    mass_g: Positive | None = None
    orientations: list[Literal["LWH", "WLH", "LHW", "HLW", "WHL", "HWL"]] | None = None
    stackable: bool | None = None
    maximum_supported_mass_g: Natural | None = None
    group: str | None = None
    handling: list[str] = Field(default_factory=list)


class Shipment(Contract):
    pickup: Stop = Field(default_factory=Stop)
    delivery: Stop = Field(default_factory=Stop)
    rate_cents: Natural | None = None
    rate_status: Literal["unknown", "quoted", "confirmed"] = "unknown"
    broker: str | None = None
    equipment: str | None = None
    exclusive_use: bool | None = None
    coloading_permitted: bool | None = None
    hazardous: bool | None = None
    special_requirements: list[str] | None = None
    pieces: list[Piece] = Field(default_factory=list)
    last_verified: AwareDatetime | None = None
    evidence: dict[str, Evidence] = Field(default_factory=dict)

    @model_validator(mode="after")
    def unique_pieces(self):
        if len({p.id for p in self.pieces}) != len(self.pieces):
            raise ValueError("piece ids must be unique within a shipment")
        if self.rate_status != "unknown" and self.rate_cents is None:
            raise ValueError("quoted/confirmed rate requires an amount")
        return self


class Observation(Contract):
    source: Identifier
    external_id: Identifier
    observed_at: AwareDatetime
    permitted_expiry: AwareDatetime
    reference: str = Field(min_length=1, max_length=1000)
    query_scope: str = Field(min_length=1, max_length=500)
    availability: Literal["unknown", "available", "unavailable", "booked"] = "unknown"
    payload: Shipment
    provenance: dict[str, Evidence] = Field(default_factory=dict)

    @model_validator(mode="after")
    def valid_expiry(self):
        if self.permitted_expiry <= self.observed_at:
            raise ValueError("expiry must follow observation")
        return self


class SourcePolicy(Contract):
    source: Identifier
    methods: list[Literal["fixture", "manual_json", "manual_csv", "manual_email", "dat_browser"]]
    retention_seconds: Positive = 3600
    authorization_reference: str = Field(min_length=1)
    export_permitted: bool = False
    model_processing_permitted: bool = False
    polling_permitted: bool = False
    query_budget_per_hour: Natural = 0


class ImportBatch(Contract):
    schema_version: Literal[1] = 1
    method: Literal["fixture", "manual_json", "manual_csv", "manual_email", "dat_browser"]
    completeness: Literal["complete", "truncated", "unknown"]
    observations: list[Observation] = Field(max_length=5000)


class DatCell(Contract):
    key: str = Field(default="", max_length=200)
    text: str = Field(max_length=512)


class DatGrid(Contract):
    headers: list[DatCell] = Field(max_length=30)
    rows: list[Annotated[list[DatCell], Field(max_length=30)]] = Field(max_length=200)
    truncated: bool = True


class DatSnapshot(Contract):
    origin: Literal["https://one.dat.com"]
    challenge: bool
    password: bool
    grids: list[DatGrid] = Field(max_length=4)


class SearchIntent(Contract):
    source: Identifier
    region: str
    equipment: str
    horizon_end: AwareDatetime
    vehicle_ids: list[Identifier]
    priority: Natural
    deadline: AwareDatetime
    permission_profile: str
    dedupe_key: Identifier


class SearchResult(Contract):
    observations: list[Observation]
    completeness: Literal["complete", "truncated", "unknown"]
    errors: list[str]
    started_at: AwareDatetime
    completed_at: AwareDatetime
    source_status: Literal["ok", "denied", "challenge", "error"]


class Box(Contract):
    x_mm: Natural
    y_mm: Natural
    z_mm: Natural
    length_mm: Positive
    width_mm: Positive
    height_mm: Positive


class Vehicle(Contract):
    id: Identifier
    cargo: Box | None = None
    obstacles: list[Box] | None = None
    door_width_mm: Positive | None = None
    door_height_mm: Positive | None = None
    front_axle_x_mm: int | None = Field(default=None, strict=True)
    rear_axle_x_mm: int | None = Field(default=None, strict=True)
    tare_front_g: Positive | None = None
    tare_rear_g: Positive | None = None
    front_rating_g: Positive | None = None
    rear_rating_g: Positive | None = None
    gvwr_g: Positive | None = None
    payload_g: Positive | None = None
    securement_verified: bool | None = None
    equipment: str | None = None
    location: Stop | None = None
    driver_available_until: AwareDatetime | None = None
    cost_cents_per_km: Natural | None = None
    labor_cents_per_hour: Natural | None = None
    floor_rating_g_per_m2: Positive | None = None
    restrictions_verified: bool | None = None
    exterior_length_mm: Positive | None = None
    exterior_width_mm: Positive | None = None
    exterior_height_mm: Positive | None = None
    driver_max_drive_seconds: Positive | None = None
    evidence: dict[str, Evidence] = Field(default_factory=dict)


class CargoPlacement(Contract):
    piece_id: Identifier
    shipment_id: Identifier
    stop_id: Identifier
    x_mm: Natural
    y_mm: Natural
    z_mm: Natural
    orientation: Literal["LWH", "WLH", "LHW", "HLW", "WHL", "HWL"]
    support: str
    unload_sequence: Natural
    instructions: str
    verified: bool = False


class JourneyPlan(Contract):
    id: Identifier
    version: Positive
    vehicle_id: Identifier
    stop_ids: list[Identifier]
    confirmed_shipments: list[Identifier]
    speculative_shipments: list[Identifier]
    confirmed_revenue_cents: Natural
    speculative_revenue_cents: Natural
    cost_breakdown_cents: dict[str, Natural]
    distance_m: Natural
    solver_status: Literal["not_run", "feasible", "optimal", "timeout", "unknown", "infeasible"]
    validation_errors: list[str]
    created_at: AwareDatetime | None = None
    vehicle_version: Positive = 1
    review_evidence: str | None = None
    reviewed_at: AwareDatetime | None = None
    expires_at: AwareDatetime | None = None
    objective: Literal["profit", "turnaround", "deadhead"] = "profit"
    stops: list["PlannedStop"] = Field(default_factory=list)
    legs: list["JourneyLeg"] = Field(default_factory=list)
    placements: list[CargoPlacement] = Field(default_factory=list)
    validation: list["ValidationFinding"] = Field(default_factory=list)
    source_versions: dict[str, str] = Field(default_factory=dict)
    source_names: list[str] = Field(default_factory=list)
    profit_cents: int = Field(default=0, strict=True)
    profit_per_day_cents: int | None = Field(default=None, strict=True)
    all_mile_rate_cents: Natural | None = None
    duration_seconds: Natural = 0
    empty_distance_m: Natural = 0
    matrix_kind: Literal["synthetic", "valhalla"] = "synthetic"
    assumptions: list[str] = Field(default_factory=list)
    approval_state: Literal["draft", "approved", "invalidated"] = "draft"
    execution_blockers: list[str] = Field(default_factory=list)
    # P0/P1 never produce an executable plan. Widen only with independent validation.
    executable: Literal[False] = False


class PlannedStop(Contract):
    id: Identifier
    shipment_id: Identifier | None = None
    action: Literal["start", "pickup", "delivery", "end"]
    location: Stop
    arrival_at: AwareDatetime
    departure_at: AwareDatetime
    onboard_after: list[Identifier]


class JourneyLeg(Contract):
    from_stop: Identifier
    to_stop: Identifier
    distance_m: Natural
    duration_seconds: Natural
    onboard: list[Identifier]
    front_axle_g: float | None = None
    rear_axle_g: float | None = None
    gross_g: Natural | None = None


class ValidationFinding(Contract):
    code: str
    message: str
    stop_id: Identifier | None = None
    piece_id: Identifier | None = None


class Costs(Contract):
    handling_per_shipment_cents: Natural = 0
    factoring_basis_points: Natural = Field(default=0, le=10000)
    quoted_risk_cents: Natural = 0
    fixed_journey_cents: Natural = 0
    minimum_profit_cents: Natural = 0


class PlanningRequest(Contract):
    vehicle_id: Identifier
    start_at: AwareDatetime | None = None
    candidate_ids: list[Identifier] = Field(default_factory=list, max_length=30)
    confirmed_ids: list[Identifier] = Field(default_factory=list, max_length=30)
    onboard_ids: list[Identifier] = Field(default_factory=list, max_length=30)
    fixed_placements: list[CargoPlacement] = Field(default_factory=list)
    frozen_stop_ids: list[Identifier] = Field(default_factory=list, max_length=60)
    horizon_seconds: Positive = Field(default=259200, le=259200)
    end_location: Stop | None = None
    matrix_kind: Literal["synthetic", "valhalla"] = "synthetic"
    time_limit_seconds: Positive = Field(default=1, le=10)
    maximum_alternatives: Positive = Field(default=3, le=3)
    costs: Costs = Field(default_factory=Costs)

    @model_validator(mode="after")
    def valid_commitments(self):
        for values in (self.candidate_ids, self.confirmed_ids, self.onboard_ids, self.frozen_stop_ids):
            if len(set(values)) != len(values):
                raise ValueError("duplicate planning identifiers")
        if not set(self.onboard_ids).issubset(self.confirmed_ids):
            raise ValueError("onboard shipments must be confirmed commitments")
        return self


class Matrix(Contract):
    node_ids: list[Identifier]
    distance_m: list[list[Natural]]
    duration_seconds: list[list[Natural]]
    toll_cents: list[list[Natural]]
    kind: Literal["synthetic", "valhalla"]
    map_version: str
    restrictions_verified: bool = False

    @model_validator(mode="after")
    def square(self):
        size = len(self.node_ids)
        if len(set(self.node_ids)) != size:
            raise ValueError("matrix node identifiers must be unique")
        for matrix in (self.distance_m, self.duration_seconds, self.toll_cents):
            if len(matrix) != size or any(len(row) != size for row in matrix):
                raise ValueError("matrix dimensions differ from node identifiers")
        return self


class VersionAction(Contract):
    expected_version: Positive
    evidence: str = Field(min_length=1, max_length=2000)


class BookingAction(VersionAction):
    action: Literal["verify", "submit_for_approval", "approve", "request", "reconcile", "cancel"]
    idempotency_key: Identifier
    result: Literal["confirmed", "rejected", "uncertain"] | None = None


class PulseRequest(Contract):
    intent: SearchIntent
    vehicle_state: Literal["OFF_DUTY", "AVAILABLE_TOMORROW", "AVAILABLE_WITHIN_6H", "AVAILABLE_WITHIN_2H",
                           "EMPTY_SEEKING", "PARTIAL_SEEKING", "FULL_IN_TRANSIT", "NEAR_FINAL_DROP"]
    trigger: Literal["timer", "manual", "alert"] = "manual"
    source_error: Literal["none", "transient", "auth_challenge"] = "none"
    resume_after_review: bool = False
    review_evidence: str | None = Field(default=None, max_length=2000)


class VehicleChange(Contract):
    vehicle: Vehicle
    expected_version: Natural = 0


class BookingCreate(Contract):
    plan_id: Identifier
    shipment_id: Identifier


class DriverEvent(Contract):
    plan_id: Identifier
    manifest_version: Positive
    expected_version: Natural = 0
    stop_id: Identifier
    kind: Literal["cargo_verified", "stop_completed", "discrepancy", "document_captured", "actual_cost", "actual_distance", "wait_time"]
    parked: Literal[True]
    evidence: str = Field(min_length=1, max_length=2000)
    idempotency_key: Identifier
    piece_ids: list[Identifier] = Field(default_factory=list)
    distance_m: Natural | None = None
    cost_cents: Natural | None = None
    wait_seconds: Natural | None = None
    document_sha256: str | None = Field(default=None, pattern="^[a-f0-9]{64}$")


class Booking(Contract):
    id: Identifier
    shipment_id: Identifier
    state: Literal["candidate", "verified", "approval_pending", "requested", "confirmed", "rejected", "uncertain", "cancelled"]
    idempotency_key: Identifier
    evidence: list[Evidence]
    version: Positive


SCHEMAS = [Evidence, Stop, Piece, Shipment, Observation, SourcePolicy, ImportBatch, DatCell, DatGrid, DatSnapshot,
           SearchIntent, SearchResult, Vehicle, CargoPlacement, JourneyPlan, Booking,
           PlannedStop, JourneyLeg, ValidationFinding, Costs, PlanningRequest, Matrix,
           VersionAction, BookingAction, PulseRequest, VehicleChange, BookingCreate, DriverEvent]
