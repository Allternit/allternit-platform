import Foundation

/// "Start from a template" on Artifacts › Make an app (FEEDBACK 71).
///
/// The first 12 are copied word for word from
/// handoffs/desktop-ui-feedback-2026-11-29/TEMPLATES-research.md
/// ("Shortlist (12) for Allternit"); Booking page, Café orders, Task board and
/// Map search come from Eoj's saved clip 22 (2026-12-24). The web (src/views/library/app-templates.ts)
/// and Android (feature/artifacts/MakeAnApp.kt) carry the same table; change
/// all three together.
///
/// `blurb` is the card's one-line description. The first four are the Desktop
/// mockup's lines (make-app-after.jpg); the others follow the same style.
struct AppTemplate: Identifiable, Hashable, Sendable {
    enum Category: String, CaseIterable, Sendable {
        case everyday = "Everyday"
        case learning = "Learning"
        case business = "Business"
        case fun = "Fun"

        /// SF Symbol for the template-group tile in the glass picker.
        var symbol: String {
            switch self {
            case .everyday: return "sun.max"
            case .learning: return "graduationcap"
            case .business: return "briefcase"
            case .fun: return "gamecontroller"
            }
        }
    }

    /// The table's "Uses Gizzi" column: does the app call the model while it runs.
    enum UsesGizzi: String, Sendable {
        case yes, no, optional
    }

    let id: String
    let name: String
    let category: Category
    let prompt: String
    let source: String
    let usesGizzi: UsesGizzi
    /// The table's "Saves data" column, word for word ("no", "yes",
    /// "optional", "the file", "the pasted text").
    let savesData: String
    let blurb: String

    /// Anything but "no" keeps something between visits, which needs the
    /// artifact db capability.
    var keepsData: Bool { savesData != "no" }
}

enum AppTemplates {
    static let all: [AppTemplate] = [
        AppTemplate(id: "flashcards", name: "Flashcard maker", category: .everyday,
                    prompt: "Flashcards for any topic: 12 cards, flip, Again / Got it, score",
                    source: "Anthropic names it", usesGizzi: .yes, savesData: "no",
                    blurb: "Cards on any topic"),
        AppTemplate(id: "budget", name: "Budget planner", category: .everyday,
                    prompt: "Monthly income and spending by category, bar chart, what's left",
                    source: "common artifact guides", usesGizzi: .no, savesData: "yes",
                    blurb: "Income, spending, what's left"),
        AppTemplate(id: "habits", name: "Habit tracker", category: .everyday,
                    prompt: "30-day heatmap, streaks, add or remove habits",
                    source: "common artifact guides", usesGizzi: .no, savesData: "yes",
                    blurb: "Daily check-ins and streaks"),
        AppTemplate(id: "meals", name: "Meal planner", category: .everyday,
                    prompt: "7 dinners for my diet plus a grocery list to tick off",
                    source: "common artifact guides", usesGizzi: .optional, savesData: "yes",
                    blurb: "A week of dinners and a list"),
        AppTemplate(id: "quiz", name: "Adaptive quiz", category: .learning,
                    prompt: "Pick a subject and level; 10 questions that adapt; a summary at the end",
                    source: "Anthropic \"learning tools\"", usesGizzi: .yes, savesData: "no",
                    blurb: "Questions that match your level"),
        AppTemplate(id: "translator", name: "Translator + phrasebook", category: .learning,
                    prompt: "Any two languages, a tone selector, saved phrases",
                    source: "Anthropic launch demo", usesGizzi: .yes, savesData: "optional",
                    blurb: "Translate and keep phrases"),
        AppTemplate(id: "tutor", name: "Personal tutor", category: .learning,
                    prompt: "Explain a topic at my level, 3 practice problems, check my answers",
                    source: "Anthropic \"coding tutor\" idea", usesGizzi: .yes, savesData: "no",
                    blurb: "Explains, then checks your work"),
        AppTemplate(id: "data-explorer", name: "Data explorer", category: .business,
                    prompt: "Paste a CSV, see stats and charts, ask questions in plain English",
                    source: "Anthropic CSV category, quickstarts Financial Data Analyst (MIT)",
                    usesGizzi: .yes, savesData: "the file",
                    blurb: "Drop in a CSV, ask"),
        AppTemplate(id: "faq", name: "Customer FAQ assistant", category: .business,
                    prompt: "Answer customer questions only from my pasted FAQ and hours",
                    source: "quickstarts Customer Support Agent (MIT)", usesGizzi: .yes, savesData: "the pasted text",
                    blurb: "Answers from your own FAQ"),
        AppTemplate(id: "quote", name: "Quote builder", category: .business,
                    prompt: "Line items, tax, discount, printable quote (a draft for review)",
                    source: "our own addition", usesGizzi: .no, savesData: "yes",
                    blurb: "Line items to a printable quote"),
        AppTemplate(id: "booking", name: "Booking page", category: .business,
                    prompt: "Pick a service, a day and an open time; no double bookings; a list of bookings I can cancel",
                    source: "saved clip 22", usesGizzi: .no, savesData: "yes",
                    blurb: "Services, days and open times"),
        AppTemplate(id: "cafe", name: "Café orders", category: .business,
                    prompt: "A menu with sizes and extras, a cart with the total, and an order list to mark ready; no card payments",
                    source: "saved clip 22", usesGizzi: .no, savesData: "yes",
                    blurb: "A menu, a cart and an order list"),
        AppTemplate(id: "board", name: "Task board", category: .business,
                    prompt: "To do, Doing and Done columns; cards with an owner and a due date; move cards between columns",
                    source: "saved clip 22", usesGizzi: .no, savesData: "yes",
                    blurb: "Cards that move from To do to Done"),
        AppTemplate(id: "map", name: "Map search", category: .everyday,
                    prompt: "My places as pins on a simple drawn map beside a list; filter by price and type; tap a pin to see the place",
                    source: "saved clip 22", usesGizzi: .no, savesData: "yes",
                    blurb: "Your places as pins and a list"),
        AppTemplate(id: "story", name: "Story game", category: .fun,
                    prompt: "Text adventure, 3 choices a turn, inventory, characters remember you",
                    source: "Anthropic \"AI games\"", usesGizzi: .yes, savesData: "no",
                    blurb: "A text adventure that remembers"),
        AppTemplate(id: "art", name: "Generative art studio", category: .fun,
                    prompt: "Sliders for color, density and seed; Randomize; Save as PNG",
                    source: "anthropics/skills algorithmic-art", usesGizzi: .no, savesData: "no",
                    blurb: "Sliders, Randomize, Save as PNG"),
    ]


    static func templates(in category: AppTemplate.Category?) -> [AppTemplate] {
        guard let category else { return all }
        return all.filter { $0.category == category }
    }

    /// The hero's typed ideas (the mockup cycles Flashcards, Budget, Quiz and
    /// the Customer FAQ): what the field types, the template the finished
    /// preview draws, and the window's address.
    struct Idea: Sendable {
        let text: String
        let templateId: String
        let address: String
    }

    static let heroIdeas: [Idea] = [
        Idea(text: "Flashcards for my Spanish class", templateId: "flashcards", address: "spanish-flashcards.app"),
        Idea(text: "A monthly budget with what's left", templateId: "budget", address: "budget.app"),
        Idea(text: "A quiz on world capitals", templateId: "quiz", address: "capitals-quiz.app"),
        Idea(text: "A customer FAQ for my bakery", templateId: "faq", address: "bakery-faq.app"),
    ]

    static func template(id: String) -> AppTemplate? { all.first { $0.id == id } }
}
