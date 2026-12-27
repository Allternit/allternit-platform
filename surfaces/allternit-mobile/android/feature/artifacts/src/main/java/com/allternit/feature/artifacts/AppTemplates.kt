package com.allternit.feature.artifacts

/** Which small animated drawing a template card shows (MakeAnApp.kt `TemplatePreview`). */
enum class TemplatePreviewKind { Flip, Bars, Heat, Meal, Quiz, Phrases, Tutor, Chart, Faq, Quote, Story, Art, Booking, Menu, Board, Map }

enum class TemplateCategory(val label: String) { Everyday("Everyday"), Learning("Learning"), Business("Business"), Fun("Fun") }

/**
 * One "Start from a template" card. The first 12 come from desktop-ui-feedback-2026-11-29/TEMPLATES-research.md; Booking page,
 * Café orders, Task board and Map search from Eoj's saved clip 22. Same table as web `app-templates.ts`: [prompt] is the starter prompt word for word and doubles as the card's one-line description.
 * [usesGizzi] = the app calls the model while it runs (the table's "Uses Gizzi" column; "optional" is not shown as a tag).
 */
data class AppTemplate(
    val name: String,
    val category: TemplateCategory,
    val prompt: String,
    val usesGizzi: Boolean,
    val preview: TemplatePreviewKind,
)

val AppTemplates: List<AppTemplate> = listOf(
    AppTemplate("Flashcard maker", TemplateCategory.Everyday, "Flashcards for any topic: 12 cards, flip, Again / Got it, score", true, TemplatePreviewKind.Flip),
    AppTemplate("Budget planner", TemplateCategory.Everyday, "Monthly income and spending by category, bar chart, what's left", false, TemplatePreviewKind.Bars),
    AppTemplate("Habit tracker", TemplateCategory.Everyday, "30-day heatmap, streaks, add or remove habits", false, TemplatePreviewKind.Heat),
    AppTemplate("Meal planner", TemplateCategory.Everyday, "7 dinners for my diet plus a grocery list to tick off", false, TemplatePreviewKind.Meal),
    AppTemplate("Adaptive quiz", TemplateCategory.Learning, "Pick a subject and level; 10 questions that adapt; a summary at the end", true, TemplatePreviewKind.Quiz),
    AppTemplate("Translator + phrasebook", TemplateCategory.Learning, "Any two languages, a tone selector, saved phrases", true, TemplatePreviewKind.Phrases),
    AppTemplate("Personal tutor", TemplateCategory.Learning, "Explain a topic at my level, 3 practice problems, check my answers", true, TemplatePreviewKind.Tutor),
    AppTemplate("Data explorer", TemplateCategory.Business, "Paste a CSV, see stats and charts, ask questions in plain English", true, TemplatePreviewKind.Chart),
    AppTemplate("Customer FAQ assistant", TemplateCategory.Business, "Answer customer questions only from my pasted FAQ and hours", true, TemplatePreviewKind.Faq),
    AppTemplate("Quote builder", TemplateCategory.Business, "Line items, tax, discount, printable quote (a draft for review)", false, TemplatePreviewKind.Quote),
    AppTemplate("Booking page", TemplateCategory.Business, "Pick a service, a day and an open time; no double bookings; a list of bookings I can cancel", false, TemplatePreviewKind.Booking),
    AppTemplate("Café orders", TemplateCategory.Business, "A menu with sizes and extras, a cart with the total, and an order list to mark ready; no card payments", false, TemplatePreviewKind.Menu),
    AppTemplate("Task board", TemplateCategory.Business, "To do, Doing and Done columns; cards with an owner and a due date; move cards between columns", false, TemplatePreviewKind.Board),
    AppTemplate("Map search", TemplateCategory.Everyday, "My places as pins on a simple drawn map beside a list; filter by price and type; tap a pin to see the place", false, TemplatePreviewKind.Map),
    AppTemplate("Story game", TemplateCategory.Fun, "Text adventure, 3 choices a turn, inventory, characters remember you", true, TemplatePreviewKind.Story),
    AppTemplate("Generative art studio", TemplateCategory.Fun, "Sliders for color, density and seed; Randomize; Save as PNG", false, TemplatePreviewKind.Art),
)

/** The animated prompt cycles through Flashcards, Budget, Quiz and the Customer FAQ (the mockup). */
val AppSampleIdeas: List<String> = listOf("Flashcard maker", "Budget planner", "Adaptive quiz", "Customer FAQ assistant")
    .mapNotNull { n -> AppTemplates.firstOrNull { it.name == n }?.prompt }
